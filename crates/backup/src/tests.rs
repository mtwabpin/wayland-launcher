//! The whole way, with the launcher's own settings and log and two parts that are made up.
use super::*;
use crate::testing::Folder;
use launcher_core::page::Page;
use launcher_core::saved::undo::steps::{self, Disk, GOOD};
use launcher_core::saved::undo::{self as undone, Keep, Next, Swap, Wanted, files, files_before, json};
use launcher_core::{Commands, Database, Event, Found, PageEvent, Settings, State};
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Instant;

/// A part of the launcher with one text to save.
struct Part {
    id: &'static str,
    text: Mutex<String>,
    broken: AtomicBool,
    /// Like a disk with an error: what was changed can't be taken back.
    stuck: AtomicBool,
}
const KEPT: &str = "kept.json";
impl Part {
    fn change(&self, new: String, keep: &Keep) -> Result<(), String> {
        let mut text = lock(&self.text);
        keep.json(KEPT, &[&*text, &new])?;
        keep.ready()?;
        *text = new;
        Ok(())
    }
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
        let more = if text.contains("long") { vec!["the first of the others".into(), "x".repeat(250)] } else { vec![] };
        Ok(vec![Found { id: "text".into(), title: "A text".into(), text, warn, more }])
    }
    fn restore(&self, folder: &Path, wanted: &[String], keep: &Keep) -> Result<Option<String>, String> {
        assert_eq!(wanted, ["text"]);
        let (new, old) = (fs::read_to_string(folder.join("text.txt")).map_err(|e| e.to_string())?, lock(&self.text).clone());
        self.change(new, keep)?;
        if self.broken.load(Relaxed) {
            if !self.stuck.load(Relaxed) {
                *lock(&self.text) = old;
            }
            return Err("the disk made a noise".into());
        }
        Ok(None)
    }
    fn undo(&self, from: &Path, keep: &Keep) -> Result<Option<String>, String> {
        let crash = keep.is_after_a_crash();
        if crash && self.stuck.load(Relaxed) {
            return Err("the disk is stuck".into());
        }
        let Some([old, new]) = json::<[String; 2]>(from, KEPT)? else { return Ok(None) };
        let now = lock(&self.text).clone();
        match launcher_core::saved::undo::next(keep, &Some(now.clone()), &Some(old.clone()), &Some(new)) {
            Next::Same => return Ok(None),
            Next::Stays => return Ok(Some(format!("{} stays", self.id))),
            Next::Back => self.change(old, keep)?,
        }
        if self.broken.load(Relaxed) && !crash {
            if !self.stuck.load(Relaxed) {
                *lock(&self.text) = now;
            }
            return Err("the disk made a noise".into());
        }
        Ok(Some(format!("{} is as before", self.id)))
    }
}

struct World {
    dir: Arc<Folder>,
    engine: Arc<Engine>,
    events: async_channel::Receiver<Event>,
    backup: Backup,
    notes: Arc<Part>,
    other: Arc<Part>,
    /// Those two, and a third one if there is one.
    parts: Vec<Arc<Part>>,
    pages: BTreeMap<u64, Page>,
}

impl World {
    /// The alarm rings by itself only when the settings change. At the start it would take an hour.
    fn new(name: &str) -> World {
        let dir = Folder::new(name);
        dir.file("config/config.toml", "");
        World::in_folder(Arc::new(dir))
    }
    fn in_folder(dir: Arc<Folder>) -> World {
        World::with(dir, &["notes", "other"])
    }
    fn with(dir: Arc<Folder>, ids: &[&'static str]) -> World {
        let part = |id| {
            Arc::new(Part { id, text: Mutex::new(format!("{id} one")), broken: AtomicBool::new(false), stuck: AtomicBool::new(false) })
        };
        let parts: Vec<_> = ids.iter().map(|id| part(*id)).collect();
        let backup = Backup::new(dir.path("state/backup"), 60 * MINUTE);
        let commands = Commands::new(Settings::new(vec![dir.path("config")], dir.path("state")));
        let (store, problem) = Database::open(&dir.path("state"));
        assert_eq!(problem, None);
        let mut providers: Vec<Arc<dyn Provider>> = vec![Arc::new(commands.clone())];
        providers.extend(parts.iter().map(|p| p.clone() as Arc<dyn Provider>));
        providers.push(Arc::new(backup.clone()));
        let (engine, events) = Engine::new(commands.config(), Arc::new(store), providers);
        World { dir, engine, events, backup, notes: parts[0].clone(), other: parts[1].clone(), parts, pages: BTreeMap::new() }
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
    fn troubles(&self) -> Vec<String> {
        troubles(&self.events)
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
        archive::unpack(file, &to, archive::LIMITS, &|_| true, &|| false).unwrap();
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
            "What this launcher recognises as a password or a key", "The secret of notes", "holds the log",
            "Aliases, notes, todos, dates and reminders are in it", "config.toml with its comments",
            "every file in the folder of a plugin",
        ] {
            assert!(text.contains(part), "“{part}” is missing in: {text}");
        }
    }
    assert!(fs::read_to_string(root.join("core/log.jsonl")).unwrap().contains("backup now"));

    *lock(&w.notes.text) = "notes two".into();
    *lock(&w.other.text) = "other two".into();
    w.run(&format!("backup restore {}", folder.join(first).display()));
    let page = w.page("Restore this backup?");
    let (once, only) = ("for 7 days or until you restore something again: “backup undo” brings it back", "only until you restore this");
    assert!(about(&page).contains(once) && !about(&page).contains(only), "{page:?}");
    let switches = World::switches(&page);
    assert_eq!((switches["notes/text"].0, switches["other/text"].0), (true, true));
    assert_eq!(*lock(&w.notes.text), "notes two", "nothing happens before the user agrees");
    w.submit(&page, PIECES, serde_json::json!({ "notes/text": true, "other/text": false, "nobody/x": true }));
    let said = w.wait_for_log("backup restore");
    assert!(said.contains("Notes") && said.contains("backup undo"), "{said}");
    assert_eq!((&**lock(&w.notes.text), &**lock(&w.other.text)), ("notes one", "other two"));
    // Its page is gone, so a second press does nothing.
    w.submit(&page, PIECES, serde_json::json!({ "other/text": true }));
    // The next one would end the way back to here. It says so before.
    w.run(&format!("backup restore {}", folder.join(first).display()));
    let page = w.page("Restore this backup?");
    let at = undo::last(&w.backup.0.place).unwrap().at;
    let before =
        format!("You can go back to before {} only until you restore this. After that, “backup undo”", make::time(at, "%-d %B %Y, %H:%M"));
    assert!(about(&page).contains(&before) && !about(&page).contains("7 days"), "{page:?}");

    // What was there comes back, also if it was changed since. And then what was restored, once more.
    *lock(&w.notes.text) = "notes three".into();
    for (title, text) in [("Undo the last restore?", "notes two"), ("Take the undo back?", "notes three")] {
        w.run("backup undo");
        let page = w.page(title);
        w.submit(&page, PIECES, serde_json::json!({}));
        let said = w.wait_for_log("backup undo");
        assert!(said.contains("Notes is as before") && said.contains("once more"), "{said}");
        assert_eq!((&**lock(&w.notes.text), &**lock(&w.other.text)), (text, "other two"));
    }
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
    assert_eq!((quiet(&w), w.troubles()), (0, vec![]));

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
    let bad = "The last backup by itself didn't work. “backup” says why";
    assert_eq!(w.troubles(), [bad]);
    let record = w.record();
    assert!(record.problem.contains("isn't there") && record.told && now() - record.tried < MINUTE);
    w.backup.0.ring();
    assert_eq!(w.record().tried, record.tried, "not again before an hour is over");
    // A launcher that starts now says it as well, although it tries nothing yet. Without a schedule nobody cares any more.
    let next = Backup::new(place.clone(), 60 * MINUTE);
    let log = Arc::new(launcher_core::store::Memory::default());
    let (engine, events) = Engine::new(Config::clone(&w.engine.config()), log, vec![Arc::new(next.clone())]);
    assert_eq!((troubles(&events), w.record().tried), (vec![bad.to_string()], record.tried));
    next.0.ring();
    assert_eq!(troubles(&events), [""; 0], "it is still the same");
    let mut config = Config::clone(&engine.config());
    config.backup.every = Every::Off;
    engine.set_config(config);
    assert_eq!(troubles(&events), [""]);
    assert_eq!(w.troubles(), [""; 0]);
    fs::rename(&away, &folder).unwrap();
    long_ago(&w);
    w.backup.0.ring();
    let record = w.record();
    assert_eq!((record.problem.as_str(), record.told, w.files().len(), quiet(&w)), ("", false, 2, 1));
    assert_eq!(w.troubles(), [""], "it is over");

    // Another launcher is at it.
    long_ago(&w);
    let turn = Turn::take(&place, PATIENCE, &|| false).unwrap();
    w.backup.0.ring();
    assert_eq!(w.files().len(), 2);
    drop(turn);

    let (_, said) = w.run("backup off");
    assert!(said.contains("Those that are there stay"), "{said}");
    long_ago(&w);
    w.backup.0.ring();
    assert_eq!(w.files().len(), 2);
}

/// What the window heard of trouble since the last time, "" for none.
fn troubles(events: &async_channel::Receiver<Event>) -> Vec<String> {
    let all = std::iter::from_fn(|| events.try_recv().ok()).filter_map(|e| if let Event::Status(all) = e { Some(all) } else { None });
    all.map(|all| all.iter().map(|s| s.line.text()).collect::<Vec<_>>().join(", ")).collect()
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

impl World {
    /// Open the question about this file and agree to these pieces. Returns what the log says.
    fn restore(&mut self, file: &Path, pieces: Value) -> String {
        self.run(&format!("backup restore {}", file.display()));
        let page = self.page("Restore this backup?");
        self.submit(&page, PIECES, pieces);
        self.wait_for_log("backup restore")
    }
    /// Of a restore, or of the undo before.
    fn undo(&mut self) -> String {
        self.run("backup undo");
        let asks = |p: &Page| ["Undo the last restore?", "Take the undo back?"].contains(&p.title.as_str());
        let page = self.until("question", |e| if let Event::Page(p) = e { Some((**p).clone()).filter(asks) } else { None });
        self.submit(&page, PIECES, serde_json::json!({}));
        self.wait_for_log("backup undo")
    }
    fn texts(&self) -> (String, String) {
        (lock(&self.notes.text).clone(), lock(&self.other.text).clone())
    }
    /// A restore of “notes” that a launcher doesn't finish.
    fn killed(&self, file: &Path) {
        let place = self.dir.path("state/backup");
        // The alarm of a restore before may be looking just now. And a program that another test starts holds every lock of this one for a moment.
        let _turn = Turn::take(&place, PATIENCE, &|| false).unwrap();
        let opened = restore::open(&self.engine, &place, file, &|| false).unwrap();
        let new = Keep::new(place.join("undo/new")).unwrap();
        new.json(".about.json", &undo::Last { at: now(), what: "backup restore x".into(), ..undo::Last::default() }).unwrap();
        self.notes.restore(&opened.root.join("notes"), &["text".into()], &new.part("notes").unwrap()).unwrap();
        new.part("other").unwrap(); // It hadn't begun with that one.
        record::care(&place).unwrap();
    }
    /// The files that tell that there is something to look after.
    fn left(&self) -> Vec<String> {
        let mut all: Vec<String> =
            fs::read_dir(self.dir.path("state/backup")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        all.retain(|n| !["lock", "work.lock", "record.json"].contains(&n.as_str()));
        all.sort();
        all
    }
}
const BOTH: [(&str, &str); 3] = [FINE, ("notes/text.txt", "theirs"), ("other/text.txt", "theirs")];

#[test]
fn what_looks_bad_is_off_and_long_lists_are_whole() {
    let mut w = World::new("careful");
    let files = [FINE, ("notes/text.txt", "evil\u{202e}, and long"), ("other/text.txt", "fine"), ("strange name/x", "x")];
    let file = foreign(&w, "x.tar.gz", &files);
    w.run(&format!("backup restore {}", file.display()));
    let page = w.page("Restore this backup?");
    let switches = World::switches(&page);
    assert_eq!((&switches["notes/text"], switches["other/text"].0), (&(false, "It looks evil".to_string()), true));
    assert!(about(&page).contains("this isn't a part of it"));
    assert!(!format!("{page:?}").contains("202e"), "what can't be seen isn't shown");
    let launcher_core::page::Body::List { rows, .. } = &page.cards[2].body else { panic!("{page:?}") };
    assert_eq!(page.cards[2].title, "The others of “A text”: 2");
    assert_eq!((rows.len(), rows[0].title.as_str(), rows[1].title.len(), rows[3].title.len()), (4, "the first of the others", 100, 54));
    assert_eq!(page.cards.len(), 3);
}

/// Thousands of files take their time, and nobody waits for that when the session ends.
#[test]
fn what_was_unpacked_waits_for_the_next_start() {
    let mut w = World::new("end");
    let files = [FINE, ("notes/text.txt", "theirs"), ("nobody/large", "not even unpacked")];
    let file = foreign(&w, "x.tar.gz", &files);
    w.run(&format!("backup restore {}", file.display()));
    let page = w.page("Restore this backup?");
    assert!(about(&page).contains("nobody here knows this part"));
    let work =
        || fs::read_dir(w.dir.path("state/backup")).unwrap().flatten().find(|e| e.file_name().to_string_lossy().starts_with("work-"));
    let unpacked = work().unwrap().path();
    assert!(unpacked.join("notes/text.txt").exists() && !unpacked.join("nobody").exists());
    let dir = w.dir.clone();
    drop(w);
    assert!(unpacked.join("notes/text.txt").exists());
    // In a test it is the same process, so somebody still seems to use it.
    let elsewhere = dir.path("elsewhere");
    fs::rename(&unpacked, &elsewhere).unwrap();
    let copied = std::process::Command::new("cp").arg("-r").args([&elsewhere, &unpacked]).status();
    assert!(copied.unwrap().success());
    let next = World::in_folder(dir);
    next.backup.0.ring();
    assert!(!unpacked.exists() && next.left().is_empty(), "{:?}", next.left());
}

#[test]
fn a_part_that_fails_stays_as_it_was() {
    let mut w = World::new("fails");
    let file = foreign(&w, "x.tar.gz", &BOTH);
    let all = || serde_json::json!({ "notes/text": true, "other/text": true });
    // Nowhere to write down how it is now: nothing is changed.
    fs::create_dir_all(w.dir.path("state/backup")).unwrap();
    fs::write(w.dir.path("state/backup/undo"), "in the way").unwrap();
    let said = w.restore(&file, all());
    assert!(said.contains("othing was changed"), "{said}");
    assert_eq!(w.texts(), ("notes one".into(), "other one".into()));
    fs::remove_file(w.dir.path("state/backup/undo")).unwrap();

    // One of two. The other one can be taken back.
    w.notes.broken.store(true, Relaxed);
    let said = w.restore(&file, all());
    assert!(said.contains("“Notes” stays as it was: the disk made a noise"), "{said}");
    assert_eq!(w.texts(), ("notes one".into(), "theirs".into()));
    // One that only fails leaves the way back that there is.
    *lock(&w.other.text) = "other two".into();
    let said = w.restore(&file, serde_json::json!({ "notes/text": true }));
    assert!(said.contains("stays as it was") && !said.contains("backup undo"), "{said}");
    w.undo();
    assert_eq!(w.texts(), ("notes one".into(), "other one".into()));

    // If the way back fails too, that isn't hidden, and it is tried again. Nothing else of this restore stays.
    w.notes.stuck.store(true, Relaxed);
    let said = w.restore(&file, all());
    assert!(said.contains("It isn't as it was before: “Notes”: the disk is stuck. That is tried again"), "{said}");
    assert_eq!(w.texts(), ("theirs".into(), "other one".into()));
    // It tries again right after that, and then only in an hour.
    let start = Instant::now();
    while !w.engine.log(None, 20).iter().any(|e| e.text().contains("can't be taken back: “Notes”")) {
        assert!(start.elapsed() < Duration::from_secs(20), "nobody has tried it again");
        std::thread::sleep(Duration::from_millis(2));
    }
    w.notes.stuck.store(false, Relaxed);
    let (_, said) = w.run("backup undo");
    assert!(said.contains("was cut off in the middle, so it was taken back. Notes is as before"), "{said}");
    assert_eq!(w.texts(), ("notes one".into(), "other one".into()));
    w.undo();
    assert_eq!(w.texts(), ("notes one".into(), "other two".into()), "the older way back is still there");
}

/// On a disk that is almost full only the small parts can go back. The page and the log say what is missing, and that comes first.
#[test]
fn an_undo_that_is_not_finished_goes_on() {
    let mut w = World::new("unfinished");
    let file = foreign(&w, "x.tar.gz", &BOTH);
    let all = || serde_json::json!({ "notes/text": true, "other/text": true });
    w.restore(&file, all());
    w.notes.broken.store(true, Relaxed);
    let said = w.undo();
    assert!(said.contains("Other is as before") && !said.contains("once more"), "{said}");
    assert!(said.contains("“Notes” stays as it was: the disk made a noise. “backup undo” tries that again"), "{said}");
    assert_eq!(w.texts(), ("theirs".into(), "other one".into()));
    w.run(&format!("backup restore {}", file.display()));
    let page = w.page("Restore this backup?");
    assert!(about(&page).contains("still has to bring back “Notes”. If you choose that here"), "{page:?}");

    w.run("backup undo");
    let page = w.page("Finish the undo?");
    assert!(about(&page).contains("couldn't bring back “Notes”. Only this is tried again now"), "{page:?}");
    w.notes.broken.store(false, Relaxed);
    w.submit(&page, PIECES, serde_json::json!({}));
    let said = w.wait_for_log("backup undo");
    assert!(said.contains("Notes is as before") && !said.contains("Other") && said.contains("once more"), "{said}");
    assert_eq!(w.texts(), ("notes one".into(), "other one".into()));
    w.run("backup undo");
    let page = w.page("Take the undo back?");
    w.submit(&page, PIECES, serde_json::json!({}));
    w.wait_for_log("backup undo");
    assert_eq!(w.texts(), ("theirs".into(), "theirs".into()));
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum How {
    Works,
    Fails,
    /// And what it did can't be taken back at once.
    Stuck,
}
use How::*;
type Texts = [String; 3];

impl World {
    fn all(&self) -> Texts {
        std::array::from_fn(|i| lock(&self.parts[i].text).clone())
    }
    fn set(&self, texts: impl Fn(usize) -> String) -> Texts {
        self.parts.iter().enumerate().for_each(|(i, p)| *lock(&p.text) = texts(i));
        self.all()
    }
    fn how(&self, how: [How; 3]) {
        for (part, how) in self.parts.iter().zip(how) {
            part.broken.store(how != Works, Relaxed);
            part.stuck.store(how == Stuck, Relaxed);
        }
    }
    /// Without the pages, and nothing may be left to settle.
    fn restore_now(&self, opened: &restore::Opened, how: [How; 3]) -> Result<undo::Done, String> {
        self.how(how);
        assert_eq!(self.settle_now(), Ok(None));
        let _turn = Turn::take(&self.backup.0.place, PATIENCE, &|| false).unwrap();
        let wanted = ["a/text", "b/text", "c/text"].map(String::from).into();
        restore::restore(&self.engine, &self.backup.0.place, opened, &wanted)
    }
    fn undo_now(&self, how: [How; 3]) -> Result<undo::Done, String> {
        self.how(how);
        assert_eq!(self.settle_now(), Ok(None));
        let _turn = Turn::take(&self.backup.0.place, PATIENCE, &|| false).unwrap();
        let place = &self.backup.0.place;
        undo::undo(&self.engine, place, &undo::last(place).ok_or(NOTHING)?)
    }
    fn settle_now(&self) -> Result<Option<String>, String> {
        self.settle_as(self.backup.0.start)
    }
    /// `start`: another number stands for another start of the launcher.
    fn settle_as(&self, start: u64) -> Result<Option<String>, String> {
        let _turn = Turn::take(&self.backup.0.place, PATIENCE, &|| false).unwrap();
        undo::settle(&self.engine, &self.backup.0.place, start)
    }
    /// After an error only those that are stuck aren't as they were. The user works on, and later the others are taken back.
    fn settles(&self, failed: Result<undo::Done, String>, how: [How; 3], before: &Texts, after: &Texts) {
        assert!(failed.unwrap_err().contains("That is tried again by itself"));
        let now = self.all();
        assert!((0..3).all(|i| now[i] == if how[i] == Stuck { &after[i] } else { &before[i] }.clone()), "{how:?}: {now:?}");
        let worked_on = self.set(|i| if how[i] == Stuck { now[i].clone() } else { format!("{} and more", now[i]) });
        assert!(self.settle_now().unwrap_err().contains("the disk is stuck"));
        assert_eq!(self.all(), worked_on);
        self.how([Works; 3]);
        assert!(self.settle_now().unwrap().unwrap().contains("so it was taken back"));
        assert_eq!(self.all(), std::array::from_fn(|i| if how[i] == Stuck { before[i].clone() } else { worked_on[i].clone() }));
    }
    /// An undo in which some parts fail, and once more after each repair. What is done already is the user's, and doesn't go forth again. Returns what
    /// the undo of that leads to.
    fn undo_in_spite_of(&self, mut how: [How; 3], to: &Texts) -> Texts {
        let from = self.all();
        let result = self.undo_now(how);
        if how.contains(&Stuck) {
            self.settles(result, how, &from, to);
            let from = self.all();
            self.undo_now([Works; 3]).unwrap();
            assert_eq!(self.all(), *to, "{how:?}");
            return from;
        }
        let mut result = result.unwrap();
        let mut expected: Texts = std::array::from_fn(|i| if how[i] == Works { to[i].clone() } else { from[i].clone() });
        loop {
            assert_eq!(self.all(), expected, "{how:?}");
            let failed: Vec<&str> = (0..3).filter(|i| how[*i] != Works).map(|i| ["A", "B", "C"][i]).collect();
            assert_eq!((&result.again, result.bad.len()), (&failed.iter().map(|f| f.to_string()).collect(), failed.len()));
            let Some(repaired) = how.iter().position(|h| *h != Works) else { return from };
            for i in (0..3).filter(|i| how[*i] == Works) {
                expected[i] = format!("{} and more", to[i]);
            }
            self.set(|i| expected[i].clone());
            how[repaired] = Works;
            expected[repaired] = to[repaired].clone();
            result = self.undo_now(how).unwrap();
        }
    }
}

/// Three parts, and each of them works, fails, or fails and can't be taken back: in an undo, in the undo of that, and in restores.
#[test]
fn nothing_is_lost_whatever_fails() {
    let dir = Folder::new("combinations");
    dir.file("config/config.toml", "");
    let w = World::with(Arc::new(dir), &["a", "b", "c"]);
    let file = foreign(&w, "x.tar.gz", &[FINE, ("a/text.txt", "theirs 0"), ("b/text.txt", "theirs 1"), ("c/text.txt", "theirs 2")]);
    let opened = restore::open(&w.engine, &w.backup.0.place, &file, &|| false).unwrap();
    let theirs: Texts = std::array::from_fn(|i| format!("theirs {i}"));
    for n in 0..27 {
        let how = [n % 3, n / 3 % 3, n / 9].map(|n| [Works, Fails, Stuck][n]);
        let (any, stuck) = (how.contains(&Works), how.contains(&Stuck));
        let start = |name: &str| {
            let mine = w.set(|i| format!("{name} {i}"));
            w.restore_now(&opened, [Works; 3]).unwrap();
            assert_eq!(w.all(), theirs);
            mine
        };
        // There, back and there again.
        let mine = start("mine");
        let forth = w.undo_in_spite_of(how, &mine);
        let back = w.undo_in_spite_of(how, &forth);
        w.undo_in_spite_of(how, &back);

        // A restore after another one. It is taken back alone, and what has failed in it isn't touched by that.
        let older = start("older");
        let mine = w.set(|i| format!("since then {i}"));
        let result = w.restore_now(&opened, how);
        if stuck {
            w.settles(result, how, &mine, &theirs);
        } else {
            let result = result.unwrap();
            assert_eq!((result.undo, result.again.len()), (any, 0));
            assert_eq!(w.all(), std::array::from_fn(|i| if how[i] == Works { theirs[i].clone() } else { mine[i].clone() }), "{how:?}");
        }
        w.undo_now([Works; 3]).unwrap();
        assert_eq!(w.all(), if any && !stuck { mine } else { older }, "{how:?}");

        // A restore while an undo still has something to do. That isn't lost, unless the restore has changed the same part.
        let mine = start("first");
        w.undo_now([Works, Works, Fails]).unwrap();
        let result = w.restore_now(&opened, how);
        let mut expected = mine;
        if stuck {
            assert!(result.is_err());
            w.how([Works; 3]);
            w.settle_now().unwrap();
        } else if how[2] == Works {
            expected[2] = theirs[2].clone();
        } else {
            assert_eq!(result.unwrap().again, if any { vec!["C"] } else { vec![] });
        }
        w.undo_now([Works; 3]).unwrap();
        assert_eq!(w.all(), expected, "{how:?}");
    }
    // Something that a newer launcher had: it waits until there is one again.
    w.restore_now(&opened, [Works; 3]).unwrap();
    let now_there = w.backup.0.place.join("undo/now");
    Keep::new(now_there.join("newer")).unwrap().ready().unwrap();
    assert_eq!(w.undo_now([Works; 3]).unwrap().again, ["Newer"]);
    assert!(now_there.join("newer.again").exists() && now_there.join("a").exists());
}

#[test]
fn a_restore_that_was_cut_off_is_taken_back() {
    let mut w = World::new("killed");
    let file = foreign(&w, "x.tar.gz", &BOTH);
    w.restore(&file, serde_json::json!({ "other/text": true }));
    let halves = |w: &World| w.engine.log(None, 100).iter().filter(|e| e.text().contains("was cut off in the middle, so")).count();

    // By itself after the start, and before anything else that somebody does with backups.
    w.killed(&file);
    while halves(&w) == 0 {
        w.backup.0.ring(); // Unless the alarm does it itself.
    }
    assert_eq!((w.texts(), halves(&w)), (("notes one".into(), "theirs".into()), 1));
    w.killed(&file);
    let (_, said) = w.run("backup undo");
    assert!(said.contains("“backup restore x” was cut off in the middle, so it was taken back"), "{said}");
    assert_eq!(w.texts(), ("notes one".into(), "theirs".into()), "it doesn't take back an older one at the same time");
    w.killed(&file);
    w.config(&w.dir.path("backups"), "off", 5);
    w.run("backup now");
    let root = w.unpack(&w.files().remove(0));
    assert_eq!(fs::read_to_string(root.join("notes/text.txt")).unwrap(), "notes one", "nothing by half gets into a backup");

    // It says so if that doesn't work, and a backup is still made.
    w.killed(&file);
    w.notes.stuck.store(true, Relaxed);
    let (_, said) = w.run("backup now");
    assert!(said.contains("can't be taken back: “Notes”: the disk is stuck") && said.contains("Saved "), "{said}");
    assert!(w.fails(&format!("backup restore {}", file.display())).contains("the disk is stuck"));
    w.notes.stuck.store(false, Relaxed);
    w.backup.0.ring();
    assert_eq!(w.texts().0, "notes one");

    // Not in 7 days either. It isn't tried again, but what was there before may be nowhere else: so it is kept, and the log says where.
    w.killed(&file);
    w.notes.stuck.store(true, Relaxed);
    let about = w.dir.path("state/backup/undo/new/.about.json");
    fs::write(&about, format!("{{\"at\":{},\"what\":\"backup restore x\"}}", now() - 8 * DAY)).unwrap();
    let older = w.dir.path("older");
    fs::rename(w.dir.path("state/backup/undo/now"), &older).unwrap();
    // The clock alone says so, and it can be wrong. So only the next start believes it.
    assert!(w.settle_now().is_err() && w.settle_now().is_err() && w.dir.path("state/backup/undo/new/notes").exists());
    let kept = w.dir.path("state/backup/undo/kept/.x.new-1-1");
    fs::create_dir_all(&kept).unwrap();
    let part = w.dir.path("state/backup/undo/new/notes/x");
    fs::create_dir(&part).unwrap();
    fs::write(part.join(".beside"), [kept.as_os_str().as_encoded_bytes(), b"\0"].concat()).unwrap();
    let text = w.settle_as(1).unwrap().unwrap();
    let left = fs::read_dir(w.dir.path("state/backup")).unwrap().flatten().map(|e| e.path());
    let left = left.into_iter().find(|p| p.file_name().unwrap().to_string_lossy().starts_with("left-")).unwrap();
    assert!(text.contains("couldn't be taken back for 7 days: “Notes”: the disk is stuck"), "{text}");
    assert!(text.contains(&*left.file_name().unwrap().to_string_lossy()) && text.contains("Keys of plugins can be in it"), "{text}");
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&left.metadata().unwrap().permissions()) & 0o777, 0o700);
    assert_eq!([w.settle_now(), w.settle_as(2)], [Ok(None), Ok(None)]);
    let old: [String; 2] = json(&left.join("new/notes"), KEPT).unwrap().unwrap();
    assert_eq!((old[0].as_str(), w.left().len()), ("notes one", 1));
    // Only what the user deletes for good goes from there too, with the folder that belongs to it.
    let kept = left.join("kept/.x.new-1-1");
    assert!(kept.exists());
    w.engine.forgotten("notes", KEPT);
    w.engine.forgotten("notes", "x");
    assert!(!left.join("new/notes").join(KEPT).exists() && !left.join("new/notes/x").exists() && !kept.exists());
    assert_eq!(w.left().len(), 1);
    fs::remove_dir_all(&left).unwrap();
    fs::create_dir(w.dir.path("state/backup/undo")).unwrap();
    fs::rename(&older, w.dir.path("state/backup/undo/now")).unwrap();
    record::care(&w.backup.0.place).unwrap();
    w.notes.stuck.store(false, Relaxed);
    *lock(&w.notes.text) = "notes one".into();

    // The older way back is still there. Killed between the two last steps, everything was done, and only the older one is still to go.
    let place = w.dir.path("state/backup/undo");
    assert_eq!(w.left(), ["care", "undo"]);
    w.killed(&file);
    fs::rename(place.join("new"), place.join("done")).unwrap();
    w.backup.0.ring();
    assert_eq!(w.texts(), ("theirs".into(), "theirs".into()));
    assert!(place.join("now/notes").exists() && !place.join("done").exists());
    w.undo();
    assert_eq!(w.texts(), ("notes one".into(), "theirs".into()));
}

/// What the user changes right after the start isn't taken back with it.
#[test]
fn what_was_cut_off_is_settled_at_the_start() {
    let w = World::new("start");
    let file = foreign(&w, "x.tar.gz", &BOTH);
    assert!(!undo::is_cut_off(&w.backup.0.place));
    w.backup.settle(w.backup.begin());
    w.killed(&file);
    assert_eq!(w.texts().0, "theirs");
    w.backup.settle(w.backup.begin());
    assert_eq!(w.texts().0, "notes one");
    assert!(w.left().is_empty() && !undo::is_cut_off(&w.backup.0.place), "{:?}", w.left());
}

/// The second one would read what the first is about to change, such as the highest number in the log, and then write over it.
#[test]
fn a_second_start_waits_for_the_first() {
    let w = World::new("at once");
    let file = foreign(&w, "x.tar.gz", &BOTH);
    w.killed(&file);
    let first = w.backup.begin();
    assert!(matches!(first, Begin::Ours(_)));
    let second = Backup::new(w.backup.0.place.clone(), 0);
    let (tell, done) = std::sync::mpsc::channel();
    std::thread::scope(|s| {
        s.spawn(|| {
            let begin = second.begin();
            tell.send(w.texts().0).unwrap();
            assert!(matches!(begin, Begin::Whole));
        });
        assert!(done.recv_timeout(Duration::from_millis(100)).is_err(), "it has to wait");
        w.backup.settle(first);
        assert_eq!(done.recv().unwrap(), "notes one");
    });
    // If that takes too long, new entries are far away from the old ones.
    let last = || w.engine.notice("x", vec![]);
    let before = last();
    w.backup.settle(Begin::Others);
    assert!(last() > before + (1 << 32));
}

/// A part that can't be there now, such as the plugins without their database on a full disk: what it has kept waits for it.
#[test]
fn a_stand_in_throws_nothing_away() {
    struct Nobody;
    impl Provider for Nobody {
        fn id(&self) -> &str {
            "notes"
        }
    }
    let w = World::new("stand-in");
    let file = foreign(&w, "x.tar.gz", &BOTH);
    w.killed(&file);
    let commands = Commands::new(Settings::new(vec![w.dir.path("config")], w.dir.path("state")));
    let (engine, _events) = Engine::new(commands.config(), Arc::new(Database::open(&w.dir.path("other")).0), vec![Arc::new(Nobody)]);
    assert!(undo::settle(&engine, &w.backup.0.place, 1).unwrap_err().contains("can't be taken back: “Notes”"));
    engine.end();
    assert_eq!(w.texts().0, "theirs");
    w.settle_as(2).unwrap();
    assert_eq!(w.texts().0, "notes one");
}

/// Two launchers, and in both of them the page asks. The second answer would take back what the first has just done.
#[test]
fn an_answer_is_only_for_what_the_page_has_shown() {
    let mut w = World::new("twice");
    let file = foreign(&w, "x.tar.gz", &BOTH);
    w.restore(&file, serde_json::json!({ "notes/text": true, "other/text": true }));
    w.run("backup undo");
    let page = w.page("Undo the last restore?");
    w.undo_now([Works; 3]).unwrap();
    let before = w.texts();
    w.submit(&page, PIECES, serde_json::json!({}));
    let said = w.wait_for_log("backup undo");
    assert!(said.contains("in the meantime, so nothing was changed"), "{said}");
    assert_eq!(w.texts(), before);
    // The new page is about what there is now. It was there before the line in the log.
    let page = w.pages.values().find(|p| p.title == "Take the undo back?").unwrap().clone();
    w.submit(&page, PIECES, serde_json::json!({}));
    w.wait_for_log("backup undo");
    assert_eq!(w.texts(), ("theirs".into(), "theirs".into()));
}

/// A part as the plugins are: a folder that is too large to be copied, and a small file.
struct Folders(PathBuf);
impl Folders {
    fn change(
        &self,
        keep: &Keep,
        file: Vec<Wanted>,
        folder: impl FnOnce(&mut Swap) -> Result<(), String>,
    ) -> Result<Option<String>, String> {
        let mut swap = files(keep, file)?;
        folder(&mut swap)?;
        let about = swap.about(&self.0.join("live"));
        keep.json("about.json", &about)?;
        keep.needs(&about.iter().filter_map(|a| a.needs()).collect::<Vec<_>>())?;
        keep.ready()?;
        swap.now()?;
        Ok(Some("changed".into()))
    }
    fn state(&self) -> [Option<String>; 2] {
        ["live/what", "file"].map(|name| fs::read_to_string(self.0.join(name)).ok())
    }
    /// Nothing of ours is beside them.
    fn others(&self) -> usize {
        fs::read_dir(&self.0).unwrap().flatten().filter(|e| e.file_name() != "live" && e.file_name() != "file").count()
    }
}
impl Provider for Folders {
    fn id(&self) -> &str {
        "folders"
    }
    fn look(&self, folder: &Path) -> Result<Vec<Found>, String> {
        fs::read(folder.join("text.txt")).map_err(|e| e.to_string())?;
        Ok(vec![Found { id: "text".into(), title: "A folder".into(), ..Found::default() }])
    }
    fn restore(&self, folder: &Path, _: &[String], keep: &Keep) -> Result<Option<String>, String> {
        let text = fs::read(folder.join("text.txt")).map_err(|e| e.to_string())?;
        self.change(keep, vec![Wanted::new(self.0.join("file"), &text)], |swap| {
            let new = swap.folder(self.0.join("live"), &self.0)?;
            launcher_core::saved::write(&new.join("what"), &text)
        })
    }
    fn undo(&self, from: &Path, keep: &Keep) -> Result<Option<String>, String> {
        let about = json::<Option<undone::Folder>>(from, "about.json")?.flatten();
        let (back, _) = files_before(from, keep)?;
        if keep.is_after_a_crash() {
            let files = back.len();
            files_now(keep, back)?;
            let (moved, _) = about.map_or(Ok((false, None)), |a| a.back(keep))?;
            return Ok((moved || files > 0).then(|| "taken back".into()));
        }
        self.change(keep, back, |swap| about.map_or(Ok(false), |a| a.before(swap, &self.0)).map(drop))
    }
}
fn files_now(keep: &Keep, wanted: Vec<Wanted>) -> Result<(), String> {
    files(keep, wanted)?.now().map(drop)
}

/// A restore, a second one, its undo and the undo of that, cut off after each step, and so is what settles it. The next start has one of the two states,
/// whole, and going back leads to the original as well as to what was there last. On a disk that is dead from then on it is the same.
#[test]
fn at_any_moment_there_is_a_way_back() {
    for disk in [GOOD, Disk { plain: true, ..GOOD }, Disk { apart: Some("far"), ..GOOD }] {
        let dir = Arc::new(Folder::new("moments"));
        dir.file("config/config.toml", "");
        dir.file("far/live/what", "original");
        dir.file("far/file", "original");
        let part = Arc::new(Folders(dir.path("far")));
        let mut w = World::with(dir, &["notes", "other"]);
        w.engine.end();
        let commands = Commands::new(Settings::new(vec![w.dir.path("config")], w.dir.path("state")));
        let (store, _) = Database::open(&w.dir.path("state"));
        w.backup = Backup::new(w.dir.path("state/backup"), 60 * MINUTE);
        let providers: Vec<Arc<dyn Provider>> = vec![Arc::new(commands.clone()), part.clone(), Arc::new(w.backup.clone())];
        (w.engine, w.events) = Engine::new(commands.config(), Arc::new(store), providers);
        let place = w.backup.0.place.clone();
        let open = |text: &str| {
            let file = foreign(&w, &format!("{text}.tar.gz"), &[FINE, ("folders/text.txt", text)]);
            restore::open(&w.engine, &place, &file, &|| false).unwrap()
        };
        let (first, second) = (open("first"), open("second"));
        let is = |text: &str| part.state() == [Some(text.to_string()), Some(text.to_string())];
        let quiet = |work: usize, what: &dyn Fn() -> Result<(), String>| {
            steps::watch(Disk { work, ..disk });
            let done = what();
            (done, steps::end())
        };
        let settle = |start: u64| w.settle_as(start).map(drop);
        let whole = |done: Result<undo::Done, String>| done.and_then(|d| if d.undo { Ok(()) } else { Err(d.bad.join(". ")) });
        let restore = |opened: &restore::Opened| {
            let _turn = Turn::take(&place, PATIENCE, &|| false).unwrap();
            whole(restore::restore(&w.engine, &place, opened, &["folders/text".to_string()].into()))
        };
        let undo = || {
            let _turn = Turn::take(&place, PATIENCE, &|| false).unwrap();
            whole(undo::undo(&w.engine, &place, &undo::last(&place).unwrap()))
        };
        let good = |what: &dyn Fn() -> Result<(), String>| assert_eq!(quiet(usize::MAX, what).0, Ok(()));

        for (what, before, after) in
            [("restore", "original", "first"), ("second", "first", "second"), ("undo", "second", "first"), ("redo", "first", "second")]
        {
            let run = || match what {
                "restore" => restore(&first),
                "second" => restore(&second),
                _ => undo(),
            };
            let mut seen = [false; 2];
            for work in 0.. {
                assert!(is(before), "{disk:?} {what} {work}");
                let (done, all) = quiet(work, &run);
                let (done, whole) = (done.is_ok(), all.len() <= work);
                assert!(done || !whole);
                if work % 3 != 0 {
                    let _ = quiet(work * 7 % 41, &|| settle(1));
                }
                good(&|| settle(2));
                let context = format!("{disk:?} {what} {work}: {:?}", all.last());
                assert!(is(before) || is(after), "{context}: {:?}", part.state());
                seen[usize::from(is(after))] = true;
                assert!(!done || is(after), "{context}");
                // Nothing is left over but what a record needs.
                let now_there =
                    fs::read_dir(place.join("undo")).into_iter().flatten().flatten().map(|e| e.file_name().into_string().unwrap());
                let mut now_there: Vec<String> = now_there.collect();
                now_there.sort();
                let (kept, some) = (now_there.contains(&"kept".into()), !now_there.is_empty());
                assert!(now_there.iter().all(|n| n == "now" || n == "kept"), "{context}: {now_there:?}");
                assert_eq!((kept, part.others()), (some && disk.apart.is_none(), usize::from(some && disk.apart.is_some())), "{context}");
                assert!(!place.join("undo/kept").exists() || fs::read_dir(place.join("undo/kept")).unwrap().count() == 1, "{context}");
                assert!(!w.left().iter().any(|n| n.starts_with("left-")));
                // Back to where this began. If it was a restore, its undo leads there.
                if is(after) {
                    match what {
                        "restore" => {
                            good(&undo);
                            assert!(is(before), "{context}");
                            good(&undo);
                            assert!(is(after), "{context}");
                            good(&undo);
                            // As if nothing had been restored yet.
                            fs::remove_dir_all(place.join("undo")).unwrap();
                            let beside =
                                fs::read_dir(&part.0).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir() && !p.ends_with("live"));
                            beside.for_each(|p| fs::remove_dir_all(p).unwrap());
                        }
                        "second" => {
                            good(&undo);
                            assert!(is(before), "{context}");
                        }
                        _ => {
                            good(&undo);
                            assert!(is(before), "{context}");
                        }
                    }
                } else if what == "second" && work % 5 == 0 && undo::last(&place).is_some_and(|l| l.what.contains("first")) {
                    // The way back from the first restore is as it was.
                    good(&undo);
                    assert!(is("original"), "{context}");
                    good(&undo);
                    assert!(is("first"), "{context}");
                }
                if whole {
                    break;
                }
            }
            assert_eq!(seen, [true; 2], "{what}");
            good(&run);
            assert!(is(after), "{disk:?} {what}");
        }
    }
}

/// What a power cut does isn't seen when a launcher is killed: what was done last can be on the disk and something before it not. So this is only about
/// the order.
#[test]
fn everything_is_on_the_disk_before_the_next_step() {
    let w = World::new("order");
    let file = foreign(&w, "x.tar.gz", &BOTH);
    let opened = restore::open(&w.engine, &w.backup.0.place, &file, &|| false).unwrap();
    let state = format!("{}/", w.dir.path("state").display());
    let steps = |work: &dyn Fn()| {
        steps::watch(GOOD);
        work();
        steps::end().iter().map(|s| s.replace(&state, "")).collect::<Vec<_>>()
    };
    let _turn = Turn::take(&w.backup.0.place, PATIENCE, &|| false).unwrap();
    let place = &w.backup.0.place;
    let restore =
        || drop(restore::restore(&w.engine, place, &opened, &["notes/text".to_string(), "other/text".to_string()].into()).unwrap());
    let undo = || drop(undo::undo(&w.engine, place, &undo::last(place).unwrap()).unwrap());
    let changes: [&dyn Fn(); 3] = [&restore, &undo, &undo];
    for change in changes {
        let all = steps(change);
        let first = |what: &str| all.iter().position(|s| s == what).unwrap_or_else(|| panic!("{what}: {all:#?}"));
        let last = |what: &str| all.iter().rposition(|s| s.starts_with(what)).unwrap_or_else(|| panic!("{what}: {all:#?}"));
        // The record is there before a part writes into it, and complete before it says so.
        let begin = all
            .iter()
            .position(|s| s.starts_with("write backup/undo/new/notes/") || s.starts_with("write backup/undo/new/other/"))
            .unwrap();
        for folder in ["sync backup/undo/new", "sync backup/undo", "sync backup"] {
            assert!(first(folder) < begin, "{folder}: {all:#?}");
        }
        for part in ["notes", "other"] {
            let (ready, folder) = (first(&format!("write backup/undo/new/{part}/.ready")), format!("sync backup/undo/new/{part}"));
            assert!(
                all[..ready].iter().rposition(|s| *s == folder)
                    > all[..ready].iter().rposition(|s| s.starts_with(&format!("write backup/undo/new/{part}/")))
            );
            assert_eq!(all[ready + 1], folder);
        }
        // It counts only when all of it is on the disk, and nothing is deleted before that is.
        let commit = first("rename backup/undo/done");
        assert_eq!(all[commit - 1], "sync backup/undo/new", "{all:#?}");
        assert!(all[commit - 2] == format!("sync {}", state.trim_end_matches('/')) && commit - 1 > last("write "), "{all:#?}");
        assert_eq!(all[commit + 1], "sync backup/undo");
        let deleted = all.iter().position(|s| s.starts_with("delete"));
        assert!(deleted.is_none_or(|n| n > last("sync backup/undo") && n > commit + 1), "{all:#?}");
    }
}

#[test]
fn the_way_back_goes_after_a_week_and_with_what_was_deleted() {
    let mut w = World::new("week");
    let file = foreign(&w, "x.tar.gz", &BOTH);
    let all = || serde_json::json!({ "notes/text": true, "other/text": true });
    let now_there = w.dir.path("state/backup/undo/now");
    w.restore(&file, all());
    let mode = |p: &Path| std::os::unix::fs::PermissionsExt::mode(&p.metadata().unwrap().permissions()) & 0o777;
    assert_eq!((mode(&now_there), mode(&now_there.join("notes")), mode(&now_there.join("notes").join(KEPT))), (0o700, 0o700, 0o600));
    // What the user deletes for good isn't there either.
    w.engine.forgotten("notes", KEPT);
    assert!(!now_there.join("notes").join(KEPT).exists() && now_there.join("other").join(KEPT).exists());
    w.undo();
    assert_eq!(w.texts(), ("theirs".into(), "other one".into()));

    let aged = |days: i64| {
        let at = now() - days * DAY;
        fs::write(now_there.join(".about.json"), format!("{{\"at\":{at},\"what\":\"x\"}}")).unwrap();
    };
    aged(6);
    w.backup.0.ring();
    assert!(now_there.exists());
    aged(8);
    assert!(w.fails("backup undo").contains("in the last 7 days"));
    w.backup.0.ring();
    assert!(now_there.exists(), "the clock may be wrong now, so only the next start believes it");
    aged(6);
    w.settle_as(1).unwrap();
    aged(8);
    w.settle_as(2).unwrap();
    assert!(now_there.exists(), "it was right again in between");
    w.settle_as(3).unwrap();
    assert!(w.left().is_empty(), "{:?}", w.left());
    // The clock was wrong then. Nobody knows when it was, so its week begins now. And not when it can't be read right now.
    w.restore(&file, all());
    aged(-40);
    [4, 5].into_iter().for_each(|start| drop(w.settle_as(start).unwrap()));
    let last = undo::last(&w.backup.0.place).unwrap();
    assert!((last.at - now()).abs() < 20_000 && last.what == "x");
    fs::write(now_there.join(".about.json"), "{").unwrap();
    [6, 7].into_iter().for_each(|start| drop(w.settle_as(start).unwrap()));
    assert!(now_there.exists());
    // Also when nobody does anything with backups.
    w.restore(&file, all());
    aged(8);
    while record::noted(&w.backup.0.place).is_empty() {
        w.backup.0.ring(); // The alarm of the restore can have its turn right now.
    }
    w.settle_as(8).unwrap();
    assert!(w.left().is_empty(), "{:?}", w.left());
}

/// What a launcher leaves that is killed while it writes a backup.
#[test]
fn halves_of_our_own_files_go_and_no_others() {
    let w = World::new("halves");
    let (folder, away) = (w.dir.path("backups"), w.dir.path("away"));
    w.config(&folder, "off", 5);
    let ours = [".launcher-backup-2026-12-25-1030-4711.part", ".launcher-backup-2026-12-25-1030-no-log-4711.part"];
    // One of another launcher or of the user, that nobody has written down, and others that are written down by whoever has damaged the record.
    let foreign =
        [".launcher-backup-2026-12-25-1031-4711.part", "letter.part", ".launcher-backup-2026-12-25-1030-x.part", "launcher-backup.tar.gz"];
    ours.iter().chain(&foreign).for_each(|name| fs::write(folder.join(name), "half").unwrap());
    fs::create_dir(folder.join(".launcher-backup-2026-12-25-1030-1.part")).unwrap();
    let mut parts: Vec<PathBuf> = ours.iter().chain(&foreign[1..]).map(|name| folder.join(name)).collect();
    parts.extend([folder.join(".launcher-backup-2026-12-25-1030-1.part"), away.join(ours[0])]);
    fs::create_dir_all(w.dir.path("state/backup")).unwrap();
    Record { parts, ..Record::default() }.write(&w.dir.path("state/backup")).unwrap();
    w.run("backup");
    assert_eq!(w.files().len(), 7, "looking at the page reads nothing if there is nothing to look after");
    w.run("backup now");
    let files = w.files();
    assert!(ours.iter().all(|name| !files.contains(&name.to_string())), "{files:?}");
    assert!(foreign.iter().all(|name| files.contains(&name.to_string())) && files.len() == 6, "{files:?}");
    assert_eq!(w.record().parts, [away.join(ours[0])], "that disk isn't here now");
    fs::create_dir(&away).unwrap();
    fs::write(away.join(ours[0]), "half").unwrap();
    w.run("backup now");
    assert!(!away.join(ours[0]).exists() && w.record().parts.is_empty());
    // And it is written down before there is anything to see.
    let seen = Mutex::new(vec![]);
    let mut begin = |part: &Path| lock(&seen).push((part.to_path_buf(), part.exists()));
    make::make(&w.engine, &w.dir.path("state/backup"), &folder, true, &|| true, &mut begin).unwrap_err();
    let seen = std::mem::take(&mut *lock(&seen));
    assert!(seen.iter().all(|(part, there)| !there && !part.exists()), "{seen:?}");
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
