//! What has failed is still said after a restart, as long as its cause is there, and `launcher run --wait status` says it to a script. The whole
//! launcher runs here as a program of its own, in a home folder of its own and without any bus.
use launcher_core::ipc::{Connection, Request, Response};
use launcher_core::server::claim;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

const PLUGIN: &str = "id = 'hello'\nname = 'Good Morning'\nversion = '1.0.0'\napi = 1\nmain = 'main.lua'\n[[command]]\nname = 'hello'\n";
const NONE: &str = "No plugin shows a line now.";
const WALLPAPER: &str = "launcher-wallpaper";

/// What `status` prints once it has this many lines. The wallpaper needs a moment to find out.
fn launcher(lines: usize) {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(40));
        println!("it hangs");
        std::process::exit(1);
    });
    let (engine, _events) = launcher_assembly::start().unwrap_or_else(|e| panic!("{e}"));
    drop(std::panic::take_hook()); // Its own hides the messages below.
    // As `launcher run --wait` does it.
    let run = |line: &str| {
        let request = Request::Run { line: line.into(), wait: true, token: None };
        let mut launcher = Connection::open("").unwrap_or_else(|e| panic!("{e:?}"));
        launcher.ask::<_, Response>(&request, Some(Duration::from_secs(10))).unwrap_or_else(|e| panic!("{line}: {e:?}")).text
    };
    run("plugin allow hello");
    let end = Instant::now() + Duration::from_secs(10);
    let mut text = run("status");
    while text.lines().count() < lines && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
        text = run("status");
    }
    text.lines().for_each(|line| println!("says: {line}"));
    engine.end();
}

struct Home(PathBuf);

impl Home {
    fn write(&self, file: &str, text: &str) {
        let file = self.0.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn start(&self, lines: usize) -> Vec<String> {
        let mut command = Command::new(self.0.join("bin/launcher-ui"));
        command.args(["said_again_after_a_restart", "--exact", "--nocapture"]).env_clear();
        command.env("TROUBLE_LINES", lines.to_string()).env("WAYLAND_DISPLAY", "trouble").env("PATH", self.0.join("bin"));
        for (name, dir) in [
            ("HOME", ""),
            ("TMPDIR", ""),
            ("XDG_RUNTIME_DIR", "run"),
            ("XDG_CONFIG_DIRS", "etc"),
            ("XDG_DATA_DIRS", "etc"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_STATE_HOME", "state"),
            ("XDG_CACHE_HOME", "cache"),
        ] {
            command.env(name, self.0.join(dir));
        }
        let out = command.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
        let mut said: Vec<String> = text.lines().filter_map(|l| l.split_once("says: ")).map(|l| l.1.to_string()).collect();
        said.sort();
        said
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `launcher-wallpaper run` here: the tests with "run" in their name. It answers at once and ends a moment later, as the real one without a screen.
#[test]
fn run_and_find_no_screen() {
    if std::env::current_exe().unwrap().file_name().unwrap() == WALLPAPER {
        let yes = |_: serde_json::Value, _: &mut _| Response { ok: true, text: String::new(), visible: false };
        let _answers = claim("wallpaper").ok().and_then(|claim| claim.serve(yes).ok()).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        std::process::exit(1);
    }
}

#[test]
fn said_again_after_a_restart() {
    if let Some(lines) = std::env::var("TROUBLE_LINES").ok().and_then(|n| n.parse().ok()) {
        return launcher(lines);
    }
    let home = Home(std::env::temp_dir().join(format!("trouble-{}", std::process::id())));
    ["bin", "run", "etc", "backups"].iter().for_each(|dir| std::fs::create_dir_all(home.0.join(dir)).unwrap());
    std::fs::copy(std::env::current_exe().unwrap(), home.0.join("bin/launcher-ui")).unwrap();
    let backup = format!("[backup]\nevery = 'daily'\nfolder = '{}'\n", home.0.join("backups").display());
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let record = |told: bool| home.write("state/launcher/backup/record.json", &format!(r#"{{"last":1,"tried":{now},"told":{told}}}"#));
    home.write("config/launcher/config.toml", &backup);
    home.write("data/launcher/plugins/hello/plugin.toml", PLUGIN);
    home.write("data/launcher/plugins/hello/main.lua", "command('hello', function() end)");
    assert_eq!(home.start(1), [NONE]);

    // Everything breaks. There is no program for the wallpaper here, and none of the computer is found.
    home.write("config/launcher/config.toml", &format!("glas = 1\n{backup}"));
    home.write("data/launcher/plugins/hello/plugin.toml", &PLUGIN.replace("api = 1", "api = 99"));
    home.write(
        "state/launcher/log.db",
        "this is no database, and it is longer than the beginning of one would be, by some words more or less",
    );
    home.write("state/launcher/wallpaper.json", r#"{"all":{"shader":"koi"}}"#);
    record(true);
    let all = [
        "The last backup by itself didn't work. “backup” says why",
        "The log couldn't be opened, so this one began empty",
        "The plugin hello doesn't work now. “plugin info hello” says why",
        "The wallpaper couldn't be started. The page “wallpaper” tries again",
        "There is a mistake in the settings. “config” shows it",
    ];
    assert_eq!(home.start(5), all);
    // The damaged log was put aside, so that is over. The others aren't. Now there is a wallpaper, but it finds no screen.
    std::fs::copy(std::env::current_exe().unwrap(), home.0.join("bin").join(WALLPAPER)).unwrap();
    let still: Vec<&str> = all.into_iter().filter(|line| !line.contains("log")).collect();
    assert_eq!(home.start(4), still);

    home.write("config/launcher/config.toml", &backup);
    home.write("data/launcher/plugins/hello/plugin.toml", PLUGIN);
    home.write("state/launcher/wallpaper.json", "{}");
    record(false);
    assert_eq!(home.start(1), [NONE]);
}
