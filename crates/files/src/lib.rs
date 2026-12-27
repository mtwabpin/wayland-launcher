//! `find`: files and folders by their name. Nothing is read before somebody types that word, the names are only in memory, and they never show up
//! in another search, in the history or in the log on the disk.
#![deny(clippy::print_stderr)] // It could end up on the disk. No names there.
mod index;
mod outside;
mod places;
mod search;
#[cfg(test)]
mod testing;

use index::{Index, LIMITS, title};
use launcher_core::config::Config;
use launcher_core::{
    Action, Activation, After, Block, Call, Choice, CommandInfo, Engine, Event, Icon, Item, Kind, Line, Output, Provider, Query, Tone,
    lock, paths,
};
use outside::{Desktop, Outside};
use percent_encoding::percent_decode_str;
use places::Places;
use serde_json::{Value, json};
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, Instant};

const NAME: &str = "find";
/// Above everything else: whoever types "find" wants nothing else.
const SCORE: i32 = 5000;
/// More than anybody looks at.
const MOST: usize = 100;
/// Whoever looks for a file after this time gets the names read again.
const OLD: Duration = Duration::from_secs(60);

pub struct Files(Arc<Inner>);

struct Inner {
    places: Places,
    outside: Box<dyn Outside>,
    state: Mutex<State>,
    engine: OnceLock<Weak<Engine>>,
}

#[derive(Default)]
struct State {
    /// From the settings.
    chosen: Option<Vec<String>>,
    terminal: Vec<String>,
    /// None: nobody has asked for it yet, or it is being read for the first time.
    index: Option<Arc<Index>>,
    read: Option<Instant>,
    /// Which folders these are. Kept, so that no letter has to wait for the disk.
    folders: Option<Vec<PathBuf>>,
    /// Stops the reading that goes on now.
    reading: Option<Arc<AtomicBool>>,
    /// The prompt has a `find` in it, so what is found later must get there.
    asked: bool,
}

impl Default for Files {
    fn default() -> Files {
        Files::with(Places::current(), Box::new(Desktop))
    }
}

/// What to look for, when the text is about files.
fn wanted(text: &str) -> Option<&str> {
    let rest = text.trim_start().strip_prefix(NAME)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// A row that says something.
fn note(id: &str, title: String, subtitle: String, score: i32, action: Action) -> Item {
    let icon = Icon::Builtin("search".into());
    let choice = Choice::ByHand;
    Item {
        id: id.into(),
        title,
        subtitle,
        icon,
        kind: Kind::Command,
        matched: vec![],
        score,
        action,
        more: vec![],
        choice,
        provider: String::new(),
    }
}

impl Files {
    fn with(places: Places, outside: Box<dyn Outside>) -> Files {
        Files(Arc::new(Inner { places, outside, state: Mutex::default(), engine: OnceLock::new() }))
    }
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    fn engine(&self) -> Option<Arc<Engine>> {
        self.engine.get().and_then(Weak::upgrade)
    }

    /// The names as they are known now. Starts to read them when that is needed, and doesn't wait for it.
    fn index(self: &Arc<Self>) -> Option<Arc<Index>> {
        let mut state = self.state();
        let old = state.read.is_none_or(|at| at.elapsed() >= OLD);
        if old && state.reading.is_none() {
            let stop = Arc::new(AtomicBool::new(false));
            let (me, mine, chosen) = (self.clone(), stop.clone(), state.chosen.clone());
            let read = move || {
                // For this thread only. The disk serves it last, too.
                let _ = rustix::process::setpriority_process(None, 19);
                let all = me.places.folders(chosen.as_deref());
                // What somebody wrote down may be anywhere.
                let (roots, far) = if chosen.is_some() { (all.clone(), vec![]) } else { me.places.near(all.clone()) };
                let mut index = Index::read(roots, &LIMITS, &mine);
                index.far = far;
                let mut state = me.state();
                if mine.load(Ordering::Relaxed) {
                    return; // The settings name other folders now.
                }
                (state.index, state.read, state.reading, state.folders) = (Some(Arc::new(index)), Some(Instant::now()), None, Some(all));
                let asked = state.asked;
                drop(state);
                if let Some(engine) = me.engine().filter(|_| asked) {
                    engine.search_again();
                }
            };
            // Without room for another thread the next letter tries again.
            if std::thread::Builder::new().name("files".into()).spawn(read).is_ok() {
                state.reading = Some(stop);
            }
        }
        state.index.clone()
    }

    fn folders(&self) -> Vec<PathBuf> {
        let mut state = self.state();
        let chosen = state.chosen.clone();
        state.folders.get_or_insert_with(|| self.places.folders(chosen.as_deref())).clone()
    }

    /// Where `find` looks, and how to change that.
    fn about(self: &Arc<Self>, out: &Output) {
        let folders = self.folders();
        let index = self.index();
        let dim = |text: &str| Line::toned(text, Tone::Dim);
        let mut lines = vec![];
        if folders.is_empty() {
            lines.push(Line::plain("“find” has no folder to look in"));
        } else {
            lines.push(Line::plain("“find” looks for names in these folders and everything below them, without what is hidden:"));
        }
        lines.extend(folders.iter().map(|f| {
            let name = title(self.places.short(f).as_bytes());
            match &index {
                Some(i) if i.far.contains(f) => Line::toned(
                    &format!("  {name} (left out: it is on a network or on a disk that comes and goes. Write it down to search it)"),
                    Tone::Warn,
                ),
                Some(i) if !i.roots.contains(f) && !f.is_dir() => dim(&format!("  {name} (not there)")),
                _ => Line::plain(&format!("  {name}")),
            }
        }));
        if let Some(index) = &index {
            lines.push(dim(&format!("{} names, only in memory", index.entries.len())));
            if index.full {
                lines.push(Line::toned(FULL, Tone::Warn));
            }
            if index.closed > 0 {
                lines.push(Line::toned(&format!("{} of the folders can't be read", index.closed), Tone::Warn));
            }
        }
        lines.push(Line::plain(&format!(
            "To look somewhere else, write this into {}:",
            paths::short(&paths::config().join(launcher_core::settings::FILE))
        )));
        lines.extend(["  [files]", "  folders = [\"~/Documents\", \"~/Projects\"]"].map(Line::plain));
        out.block(Block::Text(lines));
    }

    fn found(&self, index: &Index, text: &str, query: &Query) -> Vec<Item> {
        let found = index.find(text, MOST, || query.cancelled());
        let item = |(place, f): (i32, search::Found)| {
            let entry = &index.entries[f.entry];
            let folder = index.folder(entry);
            let path = folder.join(std::ffi::OsStr::from_bytes(index.name(entry)));
            let address = launcher_apps::file_address(&path);
            let act = |what: &str| Action::Activate(json!({ what: address }));
            let mut more = vec![("Show in its folder".to_string(), act("show"))];
            // A path with line breaks could run something where it is pasted, and one that isn't text can't be copied.
            if let Some(path) = path.to_str().filter(|p| !p.chars().any(char::is_control)) {
                more.push(("Copy the path".into(), Action::Copy(path.into())));
            }
            more.push((if entry.is_folder { "Open a terminal in it" } else { "Open a terminal there" }.into(), act("terminal")));
            let folder = title(self.places.short(&folder).as_bytes());
            Item {
                id: address.clone(),
                title: f.title,
                subtitle: if entry.is_folder { format!("Folder in {folder}") } else { folder },
                icon: Icon::Builtin("file".into()),
                kind: Kind::File,
                matched: f.matched,
                score: SCORE - place,
                action: act("open"),
                more,
                choice: Choice::Free,
                provider: String::new(),
            }
        };
        (0..).zip(found).map(item).collect()
    }
}

const FULL: &str = "There are more than 200,000 names in these folders, or very long ones, so some are missing";

impl Provider for Files {
    fn id(&self) -> &str {
        "files"
    }
    fn finds(&self) -> &'static [&'static str] {
        &["files"]
    }
    fn start(&self, engine: Weak<Engine>) {
        let _ = self.0.engine.set(engine);
    }
    fn configure(&self, config: &Arc<Config>) {
        let mut state = self.0.state();
        state.terminal = config.terminal.clone();
        if state.chosen != config.files.folders {
            if let Some(stop) = state.reading.take() {
                stop.store(true, Ordering::Relaxed);
            }
            (state.chosen, state.index, state.read, state.folders) = (config.files.folders.clone(), None, None, None);
        }
    }

    fn commands(&self) -> Vec<CommandInfo> {
        vec![CommandInfo {
            name: NAME.into(),
            usage: "[<part of a name>]".into(),
            about: "Find files and folders by their name. Alone, it says where it looks".into(),
        }]
    }

    fn search(&self, query: &Query) -> Vec<Item> {
        let wanted = wanted(&query.text);
        // Before the index is looked at, so that whoever finishes one now knows about it.
        self.0.state().asked = wanted.is_some();
        let Some(text) = wanted else { return vec![] };
        let index = self.0.index();
        let names = |folders: &[PathBuf]| folders.iter().map(|f| title(self.0.places.short(f).as_bytes())).collect::<Vec<_>>().join(", ");
        let again = || Action::Fill(query.text.clone());
        if text.is_empty() {
            let about = note(
                "find",
                "Type a part of a name".into(),
                format!("Enter says how to change where it looks: {}", names(&self.0.folders())),
                SCORE,
                Action::Run(NAME.into()),
            );
            return vec![about];
        }
        let Some(index) = index else {
            return vec![note("find:reading", "Reading the names of your files…".into(), names(&self.0.folders()), SCORE, again())];
        };
        let mut items = self.0.found(&index, text, query);
        if items.is_empty() {
            let looked = if index.roots.is_empty() {
                "There was no folder to look in. Enter: why".into()
            } else {
                format!("Looked in {}", names(&index.roots))
            };
            items.push(note("find:none", "No file or folder has this in its name".into(), looked, SCORE, Action::Run(NAME.into())));
        }
        if index.full {
            items.push(note("find:full", "Some names are missing".into(), FULL.into(), SCORE - MOST as i32 - 1, Action::Run(NAME.into())));
        }
        items
    }

    fn private(&self, command: &str) -> bool {
        wanted(command).is_some()
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        if call.rest.trim().is_empty() {
            self.0.about(out);
        } else if let Some(engine) = self.0.engine() {
            // The results show them, so the log needs nothing.
            out.forget();
            engine.send(Event::Fill(format!("{NAME} {}", call.rest)));
        }
        Ok(())
    }

    /// The engine keeps an error about a file off the disk.
    fn activate(&self, what: &Value, activation: &Activation) -> Result<After, String> {
        let (action, address) = what.as_object().and_then(|o| o.iter().next()).ok_or("this isn't a file")?;
        let encoded = address.as_str().and_then(|a| a.strip_prefix("file://")).ok_or("this isn't a file")?;
        let path = PathBuf::from(OsString::from_vec(percent_decode_str(encoded).collect()));
        let kind = path.symlink_metadata().map_err(|_| "it is no longer there")?;
        let folder = path.parent().unwrap_or(&path);
        let (terminal, token) = (self.0.state().terminal.clone(), activation.token.as_deref());
        let outside = &self.0.outside;
        match action.as_str() {
            "open" => outside.open(&path, &terminal, token)?,
            "show" if outside.show(address.as_str().unwrap_or_default(), token) => {}
            "show" => outside.open(folder, &terminal, token)?,
            _ => outside.terminal(if kind.is_dir() { &path } else { folder }, &terminal, token)?,
        }
        Ok(After::Hide)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::{Database, Entry, State as Ended, Store, store::Memory};
    use std::fs;
    use std::path::Path;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use testing::Folder;

    /// Writes down what would happen on the desktop.
    struct Pretended(Mutex<Sender<String>>, bool);
    impl Pretended {
        fn say(&self, what: &str, path: &Path, more: &str) -> Result<(), String> {
            self.0.lock().unwrap().send(format!("{what} {}{more}", path.as_os_str().as_bytes().escape_ascii())).map_err(|e| e.to_string())
        }
    }
    impl Outside for Pretended {
        fn open(&self, path: &Path, terminal: &[String], token: Option<&str>) -> Result<(), String> {
            self.say("open", path, &format!(" {} {}", terminal.join("+"), token.unwrap_or_default()))
        }
        fn terminal(&self, folder: &Path, terminal: &[String], _: Option<&str>) -> Result<(), String> {
            self.say("terminal", folder, &format!(" {}", terminal.join("+")))
        }
        fn show(&self, address: &str, _: Option<&str>) -> bool {
            self.1 && self.say("show", Path::new(address), "").is_ok()
        }
    }

    /// A home folder of its own, with a file manager or without one.
    fn files(t: &Folder, manager: bool) -> (Arc<Files>, Receiver<String>) {
        let (tell, told) = channel();
        let places = Places { home: t.path("home"), config: t.path("config") };
        (Arc::new(Files::with(places, Box::new(Pretended(Mutex::new(tell), manager)))), told)
    }

    /// Until nothing is being read.
    fn settle(files: &Files) {
        while files.0.state().reading.is_some() {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    fn titles(files: &Files, text: &str) -> Vec<String> {
        files.search(&Query::new(text)).into_iter().map(|i| i.title).collect()
    }

    #[test]
    fn reads_nothing_until_somebody_asks() {
        let t = Folder::new("asks");
        t.file("home/Documents/tax.pdf");
        let (files, _) = files(&t, true);
        files.configure(&Arc::default());
        files.opened();
        for text in ["", "tax", "fin", "finds tax", "xfind tax", "tax find"] {
            assert!(files.search(&Query::new(text)).is_empty() && !files.private(text), "{text:?}");
        }
        assert!(files.0.state().reading.is_none() && files.0.state().index.is_none());
        let row = files.search(&Query::new(" find")).remove(0);
        assert_eq!((row.action, row.choice, row.kind), (Action::Run("find".into()), Choice::ByHand, Kind::Command));
        assert!(row.subtitle.ends_with(": ~/Documents, ~/Downloads, ~/Pictures, ~/Music, ~/Videos, ~/Desktop"), "{}", row.subtitle);
        settle(&files);
        assert_eq!(titles(&files, "find tax"), ["tax.pdf"]);
        assert!(titles(&files, "tax").is_empty(), "an ordinary search never shows it");
        assert_eq!(titles(&files, "find\u{3000}nothing"), ["No file or folder has this in its name"]);
        assert!(["find", " find tax", "find\ttax"].iter().all(|l| files.private(l)));
    }

    #[test]
    fn what_can_be_done_with_them() {
        let t = Folder::new("actions");
        for name in ["100% a#b.txt", "line\nbreak.txt", "plans/x.txt"] {
            t.file(&format!("home/Documents/{name}"));
        }
        fs::write(t.path("home/Documents").join(std::ffi::OsStr::from_bytes(b"caf\xe9.txt")), "").unwrap();
        let docs = t.path("home/Documents").display().to_string();
        for manager in [true, false] {
            let (files, told) = files(&t, manager);
            files.configure(&Arc::new(Config { terminal: vec!["foot".into(), "-e".into()], ..Config::default() }));
            files.search(&Query::new("find"));
            settle(&files);
            let find = |text: &str| files.search(&Query::new(text)).remove(0);
            let go = |action: &Action| {
                let Action::Activate(data) = action else { panic!("{action:?}") };
                assert_eq!(files.activate(data, &Activation { token: Some("t".into()), ..Activation::default() }), Ok(After::Hide));
                told.recv().unwrap()
            };
            let names = |item: &Item| item.more.iter().map(|m| m.0.clone()).collect::<Vec<_>>();
            for (text, path, copies) in
                [("find 100%", "100% a#b.txt", true), ("find line", "line\\nbreak.txt", false), ("find caf", "caf\\xe9.txt", false)]
            {
                let item = find(text);
                assert_eq!((item.kind, item.subtitle.as_str(), item.choice), (Kind::File, "~/Documents", Choice::Free));
                assert_eq!(go(&item.action), format!("open {docs}/{path} foot+-e t"));
                let show = if manager { format!("show {}", item.id) } else { format!("open {docs} foot+-e t") };
                assert_eq!(go(&item.more[0].1), show);
                assert_eq!(go(&item.more.last().unwrap().1), format!("terminal {docs} foot+-e"));
                assert_eq!(names(&item).contains(&"Copy the path".to_string()), copies, "{text}");
            }
            assert_eq!(find("find 100%").more[1].1, Action::Copy(format!("{docs}/100% a#b.txt")));
            let folder = find("find plans");
            assert_eq!((folder.subtitle.as_str(), names(&folder)[2].as_str()), ("Folder in ~/Documents", "Open a terminal in it"));
            assert_eq!(go(&folder.more[2].1), format!("terminal {docs}/plans foot+-e"));
            for wrong in [
                json!(null),
                json!({}),
                json!({ "open": 1 }),
                json!({ "open": "/etc/passwd" }),
                json!({ "open": format!("file://{docs}/gone") }),
            ] {
                assert!(files.activate(&wrong, &Activation::default()).is_err(), "{wrong}");
            }
            assert!(told.try_recv().is_err());
        }
    }

    #[test]
    fn notices_new_files_and_other_folders() {
        let t = Folder::new("changes");
        t.file("home/Documents/old");
        t.file("data/elsewhere");
        let (files, _) = files(&t, true);
        files.search(&Query::new("find"));
        settle(&files);
        t.file("home/Documents/new");
        assert_eq!(titles(&files, "find new"), ["No file or folder has this in its name"]);
        files.0.state().read = Instant::now().checked_sub(OLD);
        assert_eq!(titles(&files, "find old"), ["old"], "what is known shows at once");
        settle(&files);
        assert_eq!(titles(&files, "find new"), ["new"]);
        let folders = Some(vec![t.path("data").display().to_string()]);
        files.configure(&Arc::new(Config { files: launcher_core::config::Files { folders }, ..Config::default() }));
        assert_eq!(titles(&files, "find elsewhere"), ["Reading the names of your files…"]);
        settle(&files);
        assert_eq!((titles(&files, "find elsewhere"), titles(&files, "find old").len()), (vec!["elsewhere".to_string()], 1));
        assert_eq!(files.0.state().index.as_ref().unwrap().entries.len(), 1);
    }

    fn next(events: &async_channel::Receiver<Event>, want: impl Fn(&Event) -> bool) -> Event {
        loop {
            let event = events.recv_blocking().unwrap();
            if want(&event) {
                return event;
            }
        }
    }

    /// An ordinary command, whose line is saved.
    struct Say;
    impl Provider for Say {
        fn id(&self) -> &str {
            "say"
        }
        fn commands(&self) -> Vec<CommandInfo> {
            vec![CommandInfo { name: "say".into(), usage: String::new(), about: String::new() }]
        }
        fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
            out.text(&call.rest);
            Ok(())
        }
    }

    /// With the engine and a log on the disk. Afterwards no file there has a name in it.
    #[test]
    fn names_never_reach_the_disk() {
        let t = Folder::new("disk");
        let file = t.file("home/Documents/xyzzy.pdf");
        let (files, _) = files(&t, true);
        let aliases = [("f".to_string(), "find".to_string())].into();
        let (store, _) = Database::open(&t.path("state"));
        let store = Arc::new(store);
        let (engine, events) = Engine::new(Config { aliases, ..Config::default() }, store.clone(), vec![files.clone(), Arc::new(Say)]);
        // The results come by themselves when the names have been read.
        let search = engine.search("find xyz");
        let Event::Results { items, .. } = next(
            &events,
            |e| matches!(e, Event::Results { search: s, items, .. } if *s == search && items.iter().any(|i| i.kind == Kind::File)),
        ) else {
            unreachable!()
        };
        assert_eq!((items[0].title.as_str(), items[0].provider.as_str()), ("xyzzy.pdf", "files"));
        let ended = |id| match next(&events, |e| matches!(e, Event::Entry(e) if e.id == id && e.state != Ended::Running)) {
            Event::Entry(e) => Entry::clone(&e),
            _ => unreachable!(),
        };
        for line in ["find xyzzy", "f xyzzy", "find xyzzy && find xyzzy"] {
            engine.submit(line).unwrap();
            assert!(matches!(next(&events, |e| matches!(e, Event::Fill(_))), Event::Fill(text) if text == "find xyzzy"));
        }
        let about = ended(engine.submit("find").unwrap()).text();
        for part in ["  ~/Documents\n", "~/Music (not there)", "1 names, only in memory", "[files]"] {
            assert!(about.contains(part), "{about}");
        }
        fs::remove_file(&file).unwrap();
        engine.activate(&items[0], 0, Activation::default());
        let failed = next(&events, |e| matches!(e, Event::Entry(e) if e.input == "xyzzy.pdf" && e.state != Ended::Running));
        assert!(matches!(failed, Event::Entry(e) if e.text() == "It is no longer there"));
        ended(engine.submit("say plugh").unwrap());
        while !engine.running().is_empty() {
            std::thread::yield_now();
        }
        store.flush();
        assert_eq!(engine.history(9), ["say plugh"]);
        let on_disk = |word: &str| {
            fs::read_dir(t.path("state"))
                .unwrap()
                .any(|f| fs::read(f.unwrap().path()).unwrap().windows(word.len()).any(|w| w == word.as_bytes()))
        };
        assert!(on_disk("plugh") && !on_disk("xyzzy"));
    }

    #[test]
    fn says_when_names_are_missing() {
        let t = Folder::new("full");
        let (files, _) = files(&t, true);
        let mut index = Index::of(vec![t.path("home")]);
        index.full = true;
        index.far.push(t.path("home/Music"));
        (0..300).for_each(|i| assert!(index.add(0, format!("a{i}").as_bytes(), false, &LIMITS)));
        (files.0.state().index, files.0.state().read) = (Some(Arc::new(index)), Some(Instant::now()));
        let rows = titles(&files, "find a");
        assert_eq!((rows.len(), rows.last().unwrap().as_str()), (MOST + 1, "Some names are missing"));
        let (engine, _events) = Engine::new(Config::default(), Arc::new(Memory::default()), vec![files.clone()]);
        let out = engine.entry("find", launcher_core::Source::User);
        files.run(&Call::default(), &out).unwrap();
        engine.finish(&out, Ok(()));
        let about = engine.log(None, 1)[0].text();
        assert!(about.contains(FULL) && about.contains("~/Music (left out: it is on a network"), "{about}");
    }

    /// Makes so many names in FILES_COST and measures: FILES_COST=/some/folder FILES_NAMES=200000 cargo test -p launcher-files cost -- --ignored --nocapture
    #[test]
    #[ignore]
    fn cost() {
        let folder = PathBuf::from(std::env::var_os("FILES_COST").expect("a folder to fill"));
        let count: usize = std::env::var("FILES_NAMES").unwrap().parse().unwrap();
        let words = ["report", "Invoice", "photo", "holiday", "notes", "Tax", "letter", "draft", "Größe", "backup"];
        if !folder.exists() {
            for i in 0..count {
                let dir = folder.join(format!("{}/{} {}", words[i / 1000 % 10], words[i / 10_000 % 10], i / 100));
                if i % 100 == 0 {
                    fs::create_dir_all(&dir).unwrap();
                }
                fs::write(dir.join(format!("{} {} {i:06}.pdf", words[i % 10], words[i / 7 % 10])), "").unwrap();
            }
        }
        let memory = || {
            let status = fs::read_to_string("/proc/self/status").unwrap();
            status.lines().find_map(|l| l.strip_prefix("VmRSS:")).unwrap().trim().trim_end_matches(" kB").parse::<usize>().unwrap()
        };
        let load = || fs::read_to_string("/proc/loadavg").unwrap().split(' ').next().unwrap().to_string();
        let before = memory();
        for round in 1..=3 {
            let start = Instant::now();
            let index = Index::read(vec![folder.clone()], &LIMITS, &AtomicBool::new(false));
            let read = start.elapsed();
            println!(
                "reading {round}: {} names in {read:?}, {} kB more memory, some are missing: {}, load {}",
                index.entries.len(),
                memory().saturating_sub(before),
                index.full,
                load(),
            );
            if round < 3 {
                continue;
            }
            for text in ["f", "find", "tax", "tax 0123", "invoice holiday", "größe backup report", "rprt", "zzz", "photo 199999"] {
                let time = || {
                    let start = Instant::now();
                    let found = index.find(text, MOST, || false).len();
                    (start.elapsed(), found)
                };
                let mut all: Vec<_> = (0..5).map(|_| time()).collect();
                all.sort();
                println!("  “{text}”: {} shown, median {:?}, slowest {:?}", all[0].1, all[2].0, all[4].0);
            }
        }
    }
}
