//! While the setting `plugins` is off, nothing of a plugin runs: not an installed one that is switched on, not one that
//! comes with the launcher. The whole launcher runs here as a program of its own, beside a stand-in for the worker that writes down each start.
use launcher_core::{Event, State};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const PLUGIN: &str = "version = '1.0.0'\napi = 1\nmain = 'main.lua'\nevents = ['start', 'opened', 'closed']\n[[command]]\nname = 'hello'\n\
    [[timer]]\nname = 'tick'\nevery = '1m'\n[search]\nprefix = 'h'\nmin = 1\n";

/// The launcher itself: a user who opens it, types, runs everything about plugins, and closes it.
fn launcher() {
    // Whoever reads the trap below waits for ever.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(40));
        println!("it hangs");
        std::process::exit(1);
    });
    let (engine, events) = launcher_assembly::start().unwrap_or_else(|e| panic!("{e}"));
    drop(std::panic::take_hook()); // Its own hides the messages below.
    engine.opened();
    for line in
        ["plugin reload", "plugin allow hello", "plugin enable hello", "hello", "plugin", "plugin new other", "other", "plugin info hello"]
    {
        let id = engine.submit(line).unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            match events.try_recv() {
                Ok(Event::Entry(e)) if e.id == id && e.state != State::Running => {
                    let state = if let State::Failed(why) = &e.state { why.clone() } else { format!("{:?}", e.state) };
                    println!("{line}: {}", state.replace('\n', " "));
                    break;
                }
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(1)),
            }
            assert!(Instant::now() < end, "{line} doesn't end");
        }
    }
    for text in ["h", "h x", "hello"] {
        engine.search(text);
        std::thread::sleep(Duration::from_millis(100));
    }
    engine.closed();
    std::thread::sleep(Duration::from_millis(700));
    engine.end();
}

struct Home(PathBuf);

impl Home {
    fn new() -> Home {
        let home = Home(std::env::temp_dir().join(format!("off-{}", std::process::id())));
        for dir in ["bin", "run", "etc", "config/launcher", "data/launcher/plugins/hello", "share/launcher/plugins/bundled"] {
            std::fs::create_dir_all(home.0.join(dir)).unwrap();
        }
        std::fs::copy(std::env::current_exe().unwrap(), home.0.join("bin/launcher-ui")).unwrap();
        let worker = home.0.join("bin/launcher-worker");
        std::fs::write(&worker, format!("#!/bin/sh\necho started >> {}/starts\n", home.0.display())).unwrap();
        std::fs::set_permissions(&worker, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        for (folder, id) in [("data/launcher/plugins/hello", "hello"), ("share/launcher/plugins/bundled", "bundled")] {
            std::fs::write(home.0.join(folder).join("plugin.toml"), format!("id = '{id}'\nname = '{id}'\n{PLUGIN}")).unwrap();
            std::fs::write(home.0.join(folder).join("main.lua"), "command('hello', function() end)").unwrap();
        }
        home
    }

    /// Run the launcher with these settings. Its lines, and how many workers were started.
    fn run(&self, settings: &str) -> (String, usize) {
        std::fs::write(self.0.join("config/launcher/config.toml"), settings).unwrap();
        let _ = std::fs::remove_file(self.0.join("starts"));
        let mut command = Command::new(self.0.join("bin/launcher-ui"));
        command
            .args(["nothing_of_a_plugin_runs", "--exact", "--nocapture"])
            .env_clear()
            .env("OFF_LAUNCHER", "1")
            .env("WAYLAND_DISPLAY", "off");
        for (name, dir) in [("HOME", ""), ("TMPDIR", ""), ("XDG_RUNTIME_DIR", "run"), ("XDG_CONFIG_DIRS", "etc"), ("XDG_DATA_DIRS", "etc")]
        {
            command.env(name, self.0.join(dir));
        }
        for (name, dir) in
            [("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data"), ("XDG_STATE_HOME", "state"), ("XDG_CACHE_HOME", "cache")]
        {
            command.env(name, self.0.join(dir));
        }
        let out = command.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
        (text, std::fs::read_to_string(self.0.join("starts")).map_or(0, |s| s.lines().count()))
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn everything_in(folder: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect();
    all.sort();
    all
}

#[test]
fn nothing_of_a_plugin_runs() {
    if std::env::var_os("OFF_LAUNCHER").is_some() {
        return launcher();
    }
    let home = Home::new();
    // Switched on, workers start: so this test would see them. The plugin stays installed, agreed to and enabled.
    for settings in ["", "plugins = true\n"] {
        let (text, starts) = home.run(settings);
        assert!(starts > 2, "{settings:?}: {starts} starts\n{text}");
    }

    // A folder that would stop whoever reads it: opening a pipe that nobody writes to never ends.
    let trap = home.0.join("data/launcher/plugins/trap");
    std::fs::create_dir(&trap).unwrap();
    assert!(Command::new("mkfifo").arg(trap.join("plugin.toml")).status().unwrap().success());
    let before = everything_in(&home.0.join("data/launcher/plugins"));
    for settings in ["plugins = false\n", "plugins = 'false'\n", "plugins = 0\n", "plugins = flase\n"] {
        let (text, starts) = home.run(settings);
        assert_eq!(starts, 0, "{settings:?}: {text}");
        assert_eq!(text.matches("Plugins are off").count(), 6, "{settings:?}: {text}"); // Each line that begins with “plugin”.
        for line in ["hello: ", "other: "] {
            assert!(text.lines().any(|l| l.contains(line) && !l.contains("Done")), "{settings:?}: {text}");
        }
    }
    assert_eq!(everything_in(&home.0.join("data/launcher/plugins")), before);
}
