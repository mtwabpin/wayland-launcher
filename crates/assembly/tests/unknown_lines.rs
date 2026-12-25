//! A line that nobody knows may be a password that was meant for another window. The whole launcher runs here as a program of its own and gets such
//! lines as from its window and as from `launcher run`. Then every file is read that it has written, also while it still runs.
use launcher_core::ipc::{Connection, Request, Response};
use launcher_core::{Event, State};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const LINES: [&str; 9] = [
    "xyzzy", "xyzzy one two", "help && xyzzy", "xyzzy | calc", "calc 1 && typo xyzzy", "help|xyzzy", "help \"xyzzy", "help xyzzy &&",
    "calc 1 && && help xyzzy",
];

fn everything(folder: &Path, word: &str) -> Vec<PathBuf> {
    let mut found = vec![];
    for path in fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()) {
        if path.is_dir() {
            found.extend(everything(&path, word));
        } else if path.is_file() && fs::read(&path).is_ok_and(|f| f.windows(word.len()).any(|w| w == word.as_bytes())) {
            found.push(path);
        }
    }
    found
}

/// The launcher itself.
fn launcher() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(40));
        std::process::exit(1);
    });
    let (engine, events) = launcher_assembly::start().unwrap_or_else(|e| panic!("{e}"));
    // Two crashes: one says what every one of them says, the other has something that was typed.
    let _ = std::thread::spawn(|| panic!("plain words")).join();
    let typed = String::from("xyzzy");
    let _ = std::thread::spawn(move || panic!("{typed} isn't expected here")).join();
    drop(std::panic::take_hook()); // What goes wrong in this test is no secret.

    engine.opened();
    for text in ["x", "xy", "xyz", "xyzz", "xyzzy"] {
        engine.search(text);
    }
    let finished = |line: &str| {
        let id = engine.submit(line).unwrap();
        loop {
            if let Event::Entry(e) = events.recv_blocking().unwrap()
                && e.id == id
                && e.state != State::Running
            {
                assert_eq!(e.input, line, "the window shows it");
                return matches!(e.state, State::Failed(_));
            }
        }
    };
    for line in LINES {
        assert!(finished(line), "{line}");
        let request = Request::Run { line: line.into(), wait: true, token: None };
        let answer: Response = Connection::open("").unwrap().ask(&request, Some(Duration::from_secs(10))).unwrap();
        assert!(!answer.ok, "{line}: {answer:?}");
    }
    assert!(finished("help plugh"), "known, so it is saved, and so is its error");
    let (home, start) = (PathBuf::from(std::env::var_os("HOME").unwrap()), Instant::now());
    while everything(&home.join("state"), "plugh").is_empty() {
        assert!(start.elapsed() < Duration::from_secs(10), "nothing was saved");
        std::thread::sleep(Duration::from_millis(5));
    }
    let found = everything(&home, "xyzzy");
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(engine.history(9), ["help plugh"]);
    engine.end();
}

#[test]
fn they_never_reach_the_disk() {
    if std::env::var_os("UNKNOWN_LAUNCHER").is_some() {
        return launcher();
    }
    let home = std::env::temp_dir().join(format!("unknown-{}", std::process::id()));
    for dir in ["run", "etc", "config/launcher", "data", "state/launcher", "cache"] {
        fs::create_dir_all(home.join(dir)).unwrap();
    }
    fs::write(home.join("config/launcher/config.toml"), "[aliases]\ntypo = 'hlep'\n").unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["they_never_reach_the_disk", "--exact", "--nocapture"])
        .env_clear()
        .env("UNKNOWN_LAUNCHER", "1")
        .env("WAYLAND_DISPLAY", "unknown");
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
        command.env(name, home.join(dir));
    }
    // Where `launcher start` puts what the window program says.
    let output = home.join("state/launcher/output.log");
    let ended = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(File::create(&output).unwrap()).status().unwrap();
    let said = fs::read_to_string(&output).unwrap();
    let (saved, unknown) = (everything(&home, "plugh").len(), everything(&home, "xyzzy"));
    let _ = fs::remove_dir_all(&home);
    assert!(ended.success(), "{said}");
    assert!(saved > 0 && unknown.is_empty(), "{unknown:?}\n{said}");
    assert!(said.contains("plain words") && said.matches("crashed at crates/assembly/tests/unknown_lines.rs:").count() == 2, "{said}");
}
