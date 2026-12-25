//! The whole way, with the launcher's own settings and log and two parts that are made up.
use super::*;
use crate::testing::Folder;
use launcher_core::page::Page;
use launcher_core::{Commands, Database, Event, Found, PageEvent, Settings, State};
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Instant;

/// A part of the launcher with one text to save.
struct Part {
    id: &'static str,
    text: Mutex<String>,
    broken: AtomicBool,
}
impl Provider for Part {
    fn id(&self) -> &str {
        self.id
    }
    fn save(&self, folder: &Path) -> Result<Option<String>, String> {
        fs::write(folder.join("half.txt"), "half").unwrap();
        if self.broken.load(Relaxed) {
            return Err("the disk made a noise".into());
        }
        fs::write(folder.join("text.txt"), &*lock(&self.text)).unwrap();
        Ok(Some(format!("the secret of {}", self.id)))
    }
    fn look(&self, folder: &Path) -> Result<Vec<Found>, String> {
        let text = fs::read_to_string(folder.join("text.txt")).map_err(|e| e.to_string())?;
        let warn = if text.contains("evil") { "It looks evil".into() } else { String::new() };
        Ok(vec![Found { id: "text".into(), title: "A text".into(), text, warn }])
    }
    fn restore(&self, folder: &Path) -> Result<Option<String>, String> {
        *lock(&self.text) = fs::read_to_string(folder.join("text.txt")).map_err(|e| e.to_string())?;
        Ok(None)
    }
}

struct World {
    dir: Folder,
    engine: Arc<Engine>,
    events: async_channel::Receiver<Event>,
    backup: Backup,
    notes: Arc<Part>,
    other: Arc<Part>,
    pages: BTreeMap<u64, Page>,
}

impl World {
    /// The alarm rings by itself only when the settings change. At the start it would take an hour.
    fn new(name: &str) -> World {
        let dir = Folder::new(name);
        dir.file("config/config.toml", "");
        World::in_folder(dir)
    }
    fn in_folder(dir: Folder) -> World {
        let part = |id| Arc::new(Part { id, text: Mutex::new(format!("{id} one")), broken: AtomicBool::new(false) });
        let (notes, other) = (part("notes"), part("other"));
        let backup = Backup::new(dir.path("state/backup"), 60 * MINUTE);
        let commands = Commands::new(Settings::new(vec![dir.path("config")], dir.path("state")));
        let (store, problem) = Database::open(&dir.path("state"));
        assert_eq!(problem, None);
        let providers: Vec<Arc<dyn Provider>> = vec![Arc::new(commands.clone()), notes.clone(), other.clone(), Arc::new(backup.clone())];
        let (engine, events) = Engine::new(commands.config(), Arc::new(store), providers);
        World { dir, engine, events, backup, notes, other, pages: BTreeMap::new() }
    }

    /// What the log says after this line.
    fn run(&self, line: &str) -> (State, String) {
        let id = self.engine.submit(line).unwrap();
        let start = Instant::now();
        while self.engine.running().contains(&id) {
            assert!(start.elapsed() < Duration::from_secs(20), "{line} hangs");
            std::thread::sleep(Duration::from_millis(2));
        }
        let entry = self.engine.log(Some(id + 1), 1).remove(0);
        (entry.state.clone(), entry.text())
    }
    fn fails(&self, line: &str) -> String {
        match self.run(line).0 {
            State::Failed(why) => why,
            other => panic!("{line}: {other:?}"),
        }
    }

    /// Until there is an event that fits.
    fn until<T>(&mut self, what: &str, mut fits: impl FnMut(&Event) -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            while let Ok(e) = self.events.try_recv() {
                if let Event::Page(p) = &e {
                    self.pages.insert(p.id, (**p).clone());
                }
                if let Some(t) = fits(&e) {
                    return t;
                }
            }
            assert!(start.elapsed() < Duration::from_secs(20), "no {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn page(&mut self, title: &str) -> Page {
        self.until(title, |e| match e {
            Event::Page(p) if p.title == title => Some((**p).clone()),
            _ => None,
        })
    }
    fn submit(&self, page: &Page, card: &str, values: Value) {
        let values = serde_json::from_value(values).unwrap();
        self.engine.page_event(page, PageEvent::Submit { card: card.into(), values });
    }
    /// The switches of a question, by name.
    fn switches(page: &Page) -> BTreeMap<String, (bool, String)> {
        let launcher_core::page::Body::Form { fields, .. } = &page.cards[1].body else { panic!("no form") };
        let on = |input: &launcher_core::page::Input| matches!(input, launcher_core::page::Input::Switch(true));
        fields.iter().map(|f| (f.id.clone(), (on(&f.input), f.warn.clone()))).collect()
    }
    /// What came of it. The command itself, which only opens the page, says nothing.
    fn wait_for_log(&mut self, input: &str) -> String {
        let text = |e: &launcher_core::Entry| match &e.state {
            State::Failed(why) => why.clone(),
            _ => e.text(),
        };
        self.until(input, |e| match e {
            Event::Entry(e) if e.input.starts_with(input) && e.state != State::Running => Some(text(e)).filter(|t| !t.is_empty()),
            _ => None,
        })
    }

    fn config(&self, folder: &Path, every: &str, keep: u32) {
        fs::create_dir_all(folder).unwrap();
        for (key, value) in [("folder", Value::from(folder.to_str().unwrap())), ("keep", keep.into()), ("every", every.into())] {
            self.engine.set_setting(&format!("backup.{key}"), value, By::Page).unwrap();
        }
    }
    fn files(&self) -> Vec<String> {
        let mut all: Vec<String> =
            fs::read_dir(self.dir.path("backups")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        all.sort();
        all
    }
    fn record(&self) -> Record {
        Record::read(&self.dir.path("state/backup"))
    }
    fn unpack(&self, name: &str) -> PathBuf {
        let to = self.dir.path(&format!("unpacked-{name}"));
        fs::create_dir(&to).unwrap();
        let file = fs::File::open(self.dir.path("backups").join(name)).unwrap();
        archive::unpack(file, &to, archive::LIMITS, &|| false).unwrap();
        fs::read_dir(&to).unwrap().next().unwrap().unwrap().path()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.engine.end();
    }
}

#[test]
fn there_and_back_and_there_again() {
    let mut w = World::new("whole");
    w.engine.opened();
    // Without a folder it asks for one, and then does what was asked.
    w.run("backup now");
    let page = w.page("Backup");
    assert!(about(&page).contains("Choose a folder"), "{page:?}");
    let folder = w.dir.path("backups");
    w.submit(&page, SETTINGS, serde_json::json!({ "folder": folder, "every": "off", "keep": 5, "log": true }));
    let page = w.page("Backup");
    assert!(about(&page).contains("Saved "), "{:?}", page.cards[0]);
    let [first] = &w.files()[..] else { panic!("{:?}", w.files()) };
    assert!(
        first.starts_with("launcher-backup-20")
            && first.ends_with(".tar.gz")
            && first.len() == "launcher-backup-2026-12-25-1830.tar.gz".len()
    );
    let mode = |p: &Path| std::os::unix::fs::PermissionsExt::mode(&p.metadata().unwrap().permissions()) & 0o777;
    assert_eq!((mode(&folder), mode(&folder.join(first))), (0o700, 0o600));

    // What isn't in it stands in the file, on the page and in the log.
    let root = w.unpack(first);
    let readme = fs::read_to_string(root.join("README.txt")).unwrap();
    let (_, said) = w.run("backup now");
    for text in [&readme, &said, &about(&page)] {
        for part in [
            "Passwords, keys and 2FA codes", "the secret of notes", "holds the log", "Aliases, notes, todos, dates and reminders are in it",
        ] {
            assert!(text.contains(part), "“{part}” is missing in: {text}");
        }
    }
    assert!(fs::read_to_string(root.join("core/log.jsonl")).unwrap().contains("backup now"));

    *lock(&w.notes.text) = "notes two".into();
    *lock(&w.other.text) = "other two".into();
    w.run(&format!("backup restore {}", folder.join(first).display()));
    let page = w.page("Restore this backup?");
    let switches = World::switches(&page);
    assert_eq!((switches["notes/text"].0, switches["other/text"].0), (true, true));
    assert_eq!(*lock(&w.notes.text), "notes two", "nothing happens before the user agrees");
    w.submit(&page, PIECES, serde_json::json!({ "notes/text": true, "other/text": false, "nobody/x": true }));
    let said = w.wait_for_log("backup restore");
    assert!(said.contains("Notes") && said.contains("backup undo"), "{said}");
    assert_eq!((&**lock(&w.notes.text), &**lock(&w.other.text)), ("notes one", "other two"));
    // Its page is gone, so a second press does nothing.
    w.submit(&page, PIECES, serde_json::json!({ "other/text": true }));

    w.run("backup undo");
    let page = w.page("Undo the last restore?");
    assert!(World::switches(&page)["notes/text"].0);
    w.submit(&page, PIECES, serde_json::json!({ "notes/text": true }));
    w.wait_for_log("backup undo");
    assert_eq!((&**lock(&w.notes.text), &**lock(&w.other.text)), ("notes two", "other two"));
    let work: Vec<_> = fs::read_dir(w.dir.path("state/backup")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert!(!work.iter().any(|n| n.starts_with("work-")), "something is left: {work:?}");
}

#[test]
fn a_backup_without_the_log() {
    let w = World::new("no-log");
    w.config(&w.dir.path("backups"), "off", 5);
    let (_, said) = w.run("backup now without log");
    assert!(!said.contains("holds the log"), "{said}");
    let name = w.files().remove(0);
    assert!(name.ends_with("-no-log.tar.gz"), "{name}");
    let root = w.unpack(&name);
    assert!(root.join("core/settings.json").exists() && !root.join("core/log.jsonl").exists() && !root.join("core/history.jsonl").exists());
    assert!(fs::read_to_string(root.join("README.txt")).unwrap().contains("without the log"));
    assert_eq!(w.record().last, 0, "the schedule wants one with the log");
}

#[test]
fn only_our_own_files_are_ever_deleted() {
    let w = World::new("keep");
    let folder = w.dir.path("backups");
    w.config(&folder, "off", 2);
    w.run("backup now");
    let first = w.files().remove(0);
    // The user has put something of their own there, once with the name of ours.
    fs::write(folder.join(&first), "mine now").unwrap();
    fs::write(folder.join("launcher-backup-2020-01-01-0000.tar.gz"), "from another computer").unwrap();
    w.run("backup now without log");
    (0..4).for_each(|_| drop(w.run("backup now")));
    let files = w.files();
    assert_eq!(files.len(), 5, "two foreign ones, one without the log, and the two newest: {files:?}");
    assert_eq!(fs::read_to_string(folder.join(&first)).unwrap(), "mine now");
    let record = w.record();
    assert_eq!(record.made.len(), 3);
    assert!(record.made.iter().all(make::ours));

    // One that isn't whole takes the place of none, and goes when there is a whole one.
    w.notes.broken.store(true, Relaxed);
    let (_, said) = w.run("backup now");
    assert!(said.contains("Without “Notes”, which couldn't be saved: the disk made a noise"), "{said}");
    let incomplete: Vec<_> = w.files().into_iter().filter(|f| f.contains("incomplete")).collect();
    assert_eq!((incomplete.len(), w.files().len()), (1, 6));
    let root = w.unpack(&incomplete[0]);
    assert!(!root.join("notes").exists() && root.join("other/text.txt").exists(), "half of a part is none");
    w.notes.broken.store(false, Relaxed);
    w.run("backup now");
    assert_eq!((w.files().len(), w.files().iter().any(|f| f.contains("incomplete"))), (5, false));

    // Without the record nothing is ours any more.
    fs::write(w.dir.path("state/backup/record.json"), "{").unwrap();
    (0..3).for_each(|_| drop(w.run("backup now")));
    assert_eq!(w.files().len(), 7);
}

#[test]
fn when_the_next_one_is_due() {
    let record = |last, tried| Record { last, tried, ..Record::default() };
    let now = 1000 * DAY;
    let at = |every, last, tried| due(every, &record(last, tried), Memory::default(), now);
    assert_eq!(at(Every::Off, 0, 0), None);
    assert_eq!(at(Every::Daily, now - 5, 0), Some(now - 5 + DAY));
    assert_eq!(at(Every::Weekly, now - 5, 0), Some(now - 5 + 7 * DAY));
    assert!(at(Every::Daily, 0, 0).unwrap() < now && at(Every::Daily, now - 3 * DAY, 0).unwrap() < now, "missed: at once");
    assert_eq!(at(Every::Daily, now - 3 * DAY, now - 5), Some(now - 5 + AGAIN), "it failed just now");
    assert!(at(Every::Daily, now + 400 * DAY, 0).unwrap() < now, "the clock was wrong then");
    let memory = Memory { last: now - 5, ..Memory::default() };
    assert_eq!(due(Every::Daily, &record(0, 0), memory, now), Some(now - 5 + DAY), "also when the disk is full");
}

#[test]
fn by_itself() {
    let w = World::new("schedule");
    let place = w.dir.path("state/backup");
    // Without a schedule nothing is read or made, not even the folder for it.
    w.backup.0.ring();
    assert!(!place.exists());

    // The first time comes right away, and says nothing.
    let folder = w.dir.path("backups");
    w.config(&folder, "daily", 3);
    let start = Instant::now();
    while w.record().last == 0 {
        assert!(start.elapsed() < Duration::from_secs(20), "it never rang");
        std::thread::sleep(Duration::from_millis(2));
    }
    w.backup.0.ring();
    w.backup.0.ring();
    assert_eq!(w.files().len(), 1, "one a day");
    let quiet = |w: &World| w.engine.log(None, 100).iter().filter(|e| e.text().contains("A backup didn't work")).count();
    assert_eq!(quiet(&w), 0);

    // A week without the computer, and then the disk isn't there. It is said once, and the folder isn't made.
    let long_ago = |w: &World| {
        *lock(&w.backup.0.memory) = Memory::default();
        let mut record = w.record();
        (record.last, record.tried) = (now() - 8 * DAY, now() - DAY);
        record.write(&place).unwrap();
    };
    let away = w.dir.path("away");
    fs::rename(&folder, &away).unwrap();
    (0..3).for_each(|_| {
        long_ago(&w);
        w.backup.0.ring();
    });
    assert_eq!((quiet(&w), folder.exists()), (1, false));
    let record = w.record();
    assert!(record.problem.contains("isn't there") && record.told && now() - record.tried < MINUTE);
    w.backup.0.ring();
    assert_eq!(w.record().tried, record.tried, "not again before an hour is over");
    fs::rename(&away, &folder).unwrap();
    long_ago(&w);
    w.backup.0.ring();
    let record = w.record();
    assert_eq!((record.problem.as_str(), record.told, w.files().len(), quiet(&w)), ("", false, 2, 1));

    // Another launcher is at it.
    long_ago(&w);
    let turn = Turn::take(&place, Duration::ZERO, &|| false).unwrap();
    w.backup.0.ring();
    assert_eq!(w.files().len(), 2);
    drop(turn);

    let (_, said) = w.run("backup off");
    assert!(said.contains("Those that are there stay"), "{said}");
    long_ago(&w);
    w.backup.0.ring();
    assert_eq!(w.files().len(), 2);
}

/// The lines at the top of a page.
fn about(page: &Page) -> String {
    let launcher_core::page::Body::Text(lines) = &page.cards[0].body else { panic!("no text") };
    lines.iter().map(launcher_core::Line::text).collect::<Vec<_>>().join("\n")
}

/// A file from somebody else.
fn foreign(w: &World, name: &str, files: &[(&str, &str)]) -> PathBuf {
    let from = w.dir.path(&format!("make-{name}"));
    for (path, text) in files {
        let to = from.join(path);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::write(to, text).unwrap();
    }
    let to = w.dir.path(name);
    let (all, _) = archive::files(&from).unwrap();
    archive::pack(&from, &all, &mut fs::File::create(&to).unwrap(), 0, &|| false).unwrap();
    to
}

const FINE: (&str, &str) = ("about.json", r#"{"format":1,"made_by":"launcher 1","at":5}"#);

#[test]
fn a_strange_file_is_refused() {
    let w = World::new("strange");
    let refused = |files: &[(&str, &str)]| {
        let e = w.fails(&format!("backup restore {}", foreign(&w, "x.tar.gz", files).display()));
        fs::remove_dir_all(w.dir.path("make-x.tar.gz")).unwrap();
        e
    };
    let text = ("notes/text.txt", "x");
    assert!(refused(&[text]).contains("isn't a backup"));
    assert!(refused(&[("about.json", "{}"), text]).contains("isn't a backup"));
    assert!(refused(&[("about.json", r#"{"format":2}"#), text]).contains("a newer launcher made it"));
    assert!(refused(&[("about.json", &"[".repeat(100_000)), text]).contains("can't be read"));
    assert!(refused(&[("about.json", &" ".repeat(2 << 20)), text]).contains("too large"));
    assert!(refused(&[FINE]).contains("nothing in"));
    assert!(refused(&[FINE, ("nobody/x", "x")]).contains("nobody here knows this part"));
    assert!(refused(&[("a/about.json", FINE.1), ("b/about.json", FINE.1), text]).contains("isn't a backup"));
    let plain = w.dir.file("plain.txt", "hello");
    assert!(w.fails(&format!("backup restore {}", plain.display())).contains("can't be used"));
    assert!(w.fails("backup restore /dev/zero").contains("isn't a file"));
    assert!(w.fails("backup restore x.tar.gz").contains("isn't a whole path"));
    assert!(w.fails("backup undo").contains("nothing to undo"));
    let pipe = w.dir.path("pipe");
    rustix::fs::mknodat(rustix::fs::CWD, &pipe, rustix::fs::FileType::Fifo, rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR, 0).unwrap();
    assert!(w.fails(&format!("backup restore {}", pipe.display())).contains("isn't a file"));
    let left: Vec<_> = fs::read_dir(w.dir.path("state/backup")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, ["work.lock"], "nothing is left of any of them");
}

#[test]
fn what_looks_bad_is_off_and_nothing_is_replaced_without_a_copy() {
    let mut w = World::new("careful");
    let files = [FINE, ("notes/text.txt", "evil\u{202e}"), ("other/text.txt", "fine"), ("strange name/x", "x")];
    let file = foreign(&w, "x.tar.gz", &files);
    w.run(&format!("backup restore {}", file.display()));
    let page = w.page("Restore this backup?");
    let switches = World::switches(&page);
    assert_eq!((&switches["notes/text"], switches["other/text"].0), (&(false, "It looks evil".to_string()), true));
    assert!(about(&page).contains("this isn't a part of it"));
    assert!(!format!("{page:?}").contains("202e"), "what can't be seen isn't shown");

    // One that isn't restored may be broken, but not one that is.
    w.notes.broken.store(true, Relaxed);
    w.submit(&page, PIECES, serde_json::json!({ "notes/text": true, "other/text": true }));
    let said = w.wait_for_log("backup restore");
    assert!(said.contains("nothing was replaced") || said.contains("Nothing was replaced"), "{said}");
    assert_eq!((&**lock(&w.notes.text), &**lock(&w.other.text)), ("notes one", "other one"));
    assert!(w.fails("backup undo").contains("nothing to undo"));
    w.run(&format!("backup restore {}", file.display()));
    let page = w.page("Restore this backup?");
    w.submit(&page, PIECES, serde_json::json!({ "other/text": true }));
    w.wait_for_log("backup restore");
    assert_eq!(*lock(&w.other.text), "fine");
}

#[test]
fn only_the_user() {
    let w = World::new("user");
    w.config(&w.dir.path("backups"), "off", 5);
    let out = w.engine.entry("backup now", Source::Plugin { id: "x".into(), why: String::new() });
    let call = Call { name: ID.into(), args: vec!["now".into()], ..Call::default() };
    let done = w.backup.run(&call, &out);
    assert!(done.as_ref().unwrap_err().contains("Only you"), "{done:?}");
    w.engine.finish(&out, done);
    assert_eq!(w.files().len(), 0);
}
