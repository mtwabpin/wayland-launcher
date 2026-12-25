//! From one computer to another with one file, by all parts of the launcher together. Each computer is a home folder of its own, and the launcher
//! runs there as a program of its own, without any bus: so it can't reach a keyring, or show a notification.
use launcher_core::page::{Body, Input, Page};
use launcher_core::{By, Engine, Event, PageEvent, State};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Launcher {
    engine: Arc<Engine>,
    events: async_channel::Receiver<Event>,
}

impl Launcher {
    fn until<T>(&self, what: &str, fits: impl Fn(&Event) -> Option<T>) -> T {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            match self.events.try_recv() {
                Ok(event) => {
                    if let Some(found) = fits(&event) {
                        return found;
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(1)),
            }
            assert!(Instant::now() < end, "no {what}");
        }
    }
    /// What the log says after this line.
    fn run(&self, line: &str) -> String {
        let id = self.engine.submit(line).unwrap();
        self.until(line, |e| match e {
            Event::Entry(e) if e.id == id && e.state != State::Running => Some(match &e.state {
                State::Failed(why) => why.clone(),
                _ => e.text(),
            }),
            _ => None,
        })
    }
    /// Say yes to everything on the page that this line opens. What the page asked, and what the log says then.
    fn agree(&self, line: &str) -> (String, String) {
        self.engine.submit(line).unwrap();
        let page = self.until("page", |e| if let Event::Page(p) = e { Some(Page::clone(p)) } else { None });
        let card = &page.cards[1];
        let Body::Form { fields, .. } = &card.body else { panic!("no form: {card:?}") };
        let on = |input: &Input| matches!(input, Input::Switch(true));
        let asked =
            fields.iter().map(|f| format!("[{}] {} {}: {}\n", if on(&f.input) { 'x' } else { ' ' }, f.id, f.label, f.warn)).collect();
        let values: BTreeMap<_, _> = fields.iter().map(|f| (f.id.clone(), true.into())).collect();
        self.engine.page_event(&page, PageEvent::Submit { card: card.id.clone(), values });
        let said = self.until("result", |e| match e {
            Event::Entry(e) if e.input.starts_with("backup ") && e.state != State::Running && !e.text().is_empty() => Some(e.text()),
            Event::Entry(e) if e.input.starts_with("backup ") => match &e.state {
                State::Failed(why) => Some(why.clone()),
                _ => None,
            },
            _ => None,
        });
        (asked, said)
    }
    fn shown(&self) -> String {
        let c = self.engine.config();
        format!(
            "theme {}, aliases {:?}, results {}, clipboard {}",
            c.theme.name,
            c.aliases.keys().collect::<Vec<_>>(),
            c.results,
            c.clipboard
        )
    }
}

fn launcher(step: &str) {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(60));
        println!("it hangs");
        std::process::exit(1);
    });
    let (engine, events) = launcher_assembly::start().unwrap_or_else(|e| panic!("{e}"));
    drop(std::panic::take_hook()); // Its own hides the messages below.
    let l = Launcher { engine, events };
    l.engine.opened();
    let file = std::env::var("BACKUP_FILE").unwrap_or_default();
    if step == "old" {
        l.engine.set_setting("theme", "mine", By::Page).unwrap();
        l.engine.set_setting("clipboard", true, By::Page).unwrap();
        l.engine.set_setting("backup.folder", file, By::Page).unwrap();
        l.run("alias ll = $ ls -l");
        l.run("calc 6 * 7");
        println!("{}\n{}", l.run("backup now"), l.shown());
    } else {
        l.run("alias old = calc 1");
        println!("before: {}", l.shown());
        let (asked, said) = l.agree(&format!("backup restore {file}"));
        println!("{asked}{said}\nafter: {}\nplugin: {}", l.shown(), l.run("plugin info hello").replace('\n', " "));
        println!("log: {:?}", l.engine.log(None, 50).iter().map(|e| e.input.clone()).collect::<Vec<_>>());
        println!("just undo: {}", l.run("undo"));
        let (asked, said) = l.agree("backup undo");
        println!("{asked}{said}\nundone: {}", l.shown());
    }
    l.engine.end();
}

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Home {
        let home = Home(std::env::temp_dir().join(format!("backup-{name}-{}", std::process::id())));
        for folder in ["config/launcher/themes", "data/launcher/plugins/hello", "state", "cache", "run", "none", "backups"] {
            std::fs::create_dir_all(home.0.join(folder)).unwrap();
        }
        home
    }
    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.0.join(name), text).unwrap();
    }
    fn run(&self, step: &str, file: &std::path::Path) -> String {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["to_another_computer", "--exact", "--nocapture"]).env_clear();
        for (name, value) in [("BACKUP_STEP", step), ("WAYLAND_DISPLAY", "backup"), ("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nowhere")] {
            command.env(name, value);
        }
        command.env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nowhere").env("BACKUP_FILE", file);
        for (name, folder) in [
            ("HOME", ""),
            ("TMPDIR", ""),
            ("XDG_RUNTIME_DIR", "run"),
            ("XDG_CONFIG_DIRS", "none"),
            ("XDG_DATA_DIRS", "none"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_STATE_HOME", "state"),
            ("XDG_CACHE_HOME", "cache"),
        ] {
            command.env(name, self.0.join(folder));
        }
        let out = command.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
        text
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn to_another_computer() {
    if let Ok(step) = std::env::var("BACKUP_STEP") {
        return launcher(&step);
    }
    let (old, new) = (Home::new("old"), Home::new("new"));
    old.write(
        "config/launcher/config.toml",
        "results = 9\n[calendar]\nsources = ['https://calendar.example/private-hunter2hunter2/basic.ics']\n",
    );
    old.write("config/launcher/themes/mine.toml", "base = 'nord'\naccent = '#102030'\n");
    old.write("data/launcher/plugins/hello/plugin.toml", "id = 'hello'\nname = 'Hello'\nversion = '1.0.0'\napi = 1\nmain = 'main.lua'\n");
    old.write("data/launcher/plugins/hello/main.lua", "command('hello', function() end)");
    std::fs::remove_dir(new.0.join("data/launcher/plugins/hello")).unwrap();

    let said = old.run("old", &old.0.join("backups"));
    assert!(said.contains("Saved ") && said.contains("the address of 1 calendar") && said.contains("holds the log"), "{said}");
    let files: Vec<PathBuf> = std::fs::read_dir(old.0.join("backups")).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(files.len(), 1, "{files:?}");
    // Any other program can read it, too.
    let tar = |option: &str| Command::new("tar").arg(option).arg(&files[0]).output().unwrap();
    let all = String::from_utf8_lossy(&tar("-xzOf").stdout).into_owned();
    assert!(all.contains("$ ls -l") && all.contains("#102030") && !all.contains("hunter2"), "{all}");

    let said = new.run("new", &files[0]);
    for part in [
        "before: theme gruvbox, aliases [\"old\"]",
        "[x] core/settings",
        "[x] core/themes",
        "[ ] core/aliases",
        "after: theme mine, aliases [\"ll\"], results 9, clipboard false",
        "\"alias ll = $ ls -l\"",
        "just undo: The last change was a backup that was restored. “backup undo” takes it back",
        "undone: theme gruvbox, aliases [\"old\"]",
    ] {
        assert!(said.contains(part), "“{part}” is missing: {said}");
    }
    assert!(!said.contains("apps/apps"), "what is the same isn't offered: {said}");
    assert!(new.0.join("data/launcher/plugins/hello/main.lua").exists() && !said.contains("hunter2"), "{said}");
    println!("{}\n{said}", String::from_utf8_lossy(&tar("-tzvf").stdout));
}
