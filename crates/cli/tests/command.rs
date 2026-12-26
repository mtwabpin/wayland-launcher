//! The real command against a stand-in for the window program, in a home and a runtime folder of its own.
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

/// The home, and the folder with the programs.
struct Home(PathBuf, PathBuf);

impl Home {
    fn new(name: &str) -> Home {
        let unique = format!("cli-{}-{name}", std::process::id());
        let (dir, bin) = (std::env::temp_dir().join(&unique), Path::new(env!("CARGO_TARGET_TMPDIR")).join(&unique));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(&bin).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let built = Path::new(env!("CARGO_BIN_EXE_launcher"));
        // Links and not copies: a file that was just written can't be started while another test starts a program (ETXTBSY).
        fs::hard_link(built, bin.join("launcher")).unwrap();
        fs::hard_link(built.with_file_name("examples").join("fake-ui"), bin.join("launcher-ui")).unwrap();
        Home(dir, bin)
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(self.1.join("launcher"));
        c.args(args).env_clear().env("HOME", &self.0).env("XDG_RUNTIME_DIR", &self.0).env("WAYLAND_DISPLAY", "none-1");
        // Without a PATH the system's own programs are found, and with them a launcher that is installed.
        c.env("PATH", self.0.join("no-programs"));
        // Without these, D-Bus falls back to the buses of the person at this computer: a test must not be able to shut it down.
        let nowhere = format!("unix:path={}", self.0.join("no-bus").display());
        c.env("DBUS_SESSION_BUS_ADDRESS", &nowhere).env("DBUS_SYSTEM_BUS_ADDRESS", &nowhere);
        c
    }
    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }
    fn expect(&self, args: &[&str], code: i32, part: &str) {
        let o = self.run(args);
        let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert_eq!(o.status.code(), Some(code), "{args:?}: {text}");
        assert!(text.contains(part), "{args:?}: {text}");
    }
    fn events(&self) -> Vec<String> {
        fs::read_to_string(self.0.join("events")).unwrap_or_default().lines().map(String::from).collect()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = self.run(&["quit"]);
        let _ = (fs::remove_dir_all(&self.0), fs::remove_dir_all(&self.1));
    }
}

#[test]
fn a_day_with_the_launcher() {
    let home = Home::new("day");
    home.expect(&["status"], 1, "isn't running");
    home.expect(&["run", "echo", "x"], 1, "isn't running");
    home.expect(&["hide"], 0, "");
    home.expect(&["quit"], 0, "");

    assert!(home.command(&["toggle"]).env("XDG_ACTIVATION_TOKEN", "t1").status().unwrap().success());
    assert_eq!(home.events(), [r#"start ["--show"] token Some("t1") launcher"#]);
    let log = home.0.join(".local/state/launcher/output.log");
    assert_eq!((log.metadata().unwrap().mode() & 0o777, log.parent().unwrap().metadata().unwrap().mode() & 0o777), (0o600, 0o700));

    assert!(home.command(&["toggle"]).env("XDG_ACTIVATION_TOKEN", "t2").status().unwrap().success());
    home.expect(&["status"], 0, "hidden");
    home.expect(&["show", "fire", "fox"], 0, "");
    home.expect(&["hide"], 0, "");
    home.expect(&["run", "--wait", "echo", "a  b"], 0, "a  b\n");
    home.expect(&["run", "--wait", "fail now"], 1, "now\nIt broke");
    home.expect(&["run", "fail now"], 0, "");
    home.expect(&["run", "--show", "--wait", "echo", "--wait"], 0, "--wait\n");
    home.expect(&["status"], 0, "shown");
    home.expect(&["quit"], 0, "");
    home.expect(&["status"], 1, "isn't running");
    let expected =
        [r#"Toggle { token: Some("t2") }"#, r#"Show { token: None, text: Some("fire fox") }"#, "Hide", "Reveal(SyncSender { .. })"];
    assert_eq!(home.events()[1..], expected);

    // Started for a line: hidden, so that the line opens the window. Without --show nothing is started.
    home.expect(&["run", "echo", "x"], 1, "isn't running");
    let before = home.events().len();
    let line = home.command(&["run", "--show", "--wait", "echo", "one"]).env("XDG_ACTIVATION_TOKEN", "t3").output().unwrap();
    assert_eq!((line.status.code(), line.stdout), (Some(0), b"one\n".to_vec()));
    assert_eq!(home.events()[before..], ["start [] token None launcher", "Reveal(SyncSender { .. })"]);
    home.expect(&["status"], 0, "shown");
    home.expect(&["quit"], 0, "");

    // Started by `show` with a text: the text arrives too.
    home.expect(&["show", "fire"], 0, "");
    home.expect(&["quit"], 0, "");
    assert_eq!(home.events().last().unwrap(), r#"Show { token: None, text: Some("fire") }"#);
}

#[test]
fn wrong_use_and_a_broken_window() {
    let home = Home::new("wrong");
    home.expect(&["dance"], 2, "no command “dance”");
    home.expect(&["toggle", "x"], 2, "doesn't take “x”");
    home.expect(&["run", "--wait", "--show"], 2, "needs a line");
    home.expect(&["help"], 0, "Usage: launcher");
    home.expect(&["version"], 0, env!("CARGO_PKG_VERSION"));
    fs::write(home.0.join("broken"), "").unwrap();
    home.expect(&["toggle"], 1, "no graphics card today");
    home.expect(&["run", "--show", "echo", "x"], 1, "no graphics card today");
    fs::remove_file(home.1.join("launcher-ui")).unwrap();
    home.expect(&["toggle"], 1, "can't start launcher-ui");
    home.expect(&["start"], 1, "can't start launcher-ui");
    let o = home.command(&["toggle"]).env_remove("XDG_RUNTIME_DIR").output().unwrap();
    assert!(o.status.code() == Some(1) && String::from_utf8_lossy(&o.stderr).contains("XDG_RUNTIME_DIR"));
}

#[test]
fn impatient_user() {
    let home = Home::new("impatient");
    let all: Vec<_> = (0..6).map(|_| home.command(&["show"]).spawn().unwrap()).collect();
    assert!(all.into_iter().all(|mut c| c.wait().unwrap().success()));
    assert_eq!(home.events().iter().filter(|e| e.starts_with("start")).count(), 1);

    // In use on every key press. A loaded machine gets some slack: this is about seconds, not about microseconds.
    let before = Instant::now();
    (0..50).for_each(|_| home.expect(&["toggle"], 0, ""));
    println!("{:?} for each toggle", before.elapsed() / 50);
    assert!(before.elapsed() < Duration::from_secs(5));
}
