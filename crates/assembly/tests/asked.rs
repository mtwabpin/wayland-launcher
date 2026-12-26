//! What one part of the launcher asks of the others, in the launcher as it really is put together, without any stand-in for a part. Otherwise nobody
//! notices that no part of it answers: a test of the plugins alone has an invented battery, and in the launcher they got none.
use launcher_core::paths;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// Whoever starts it reads what comes out, and would wait for ever.
fn end_in_time() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(40));
        println!("it hangs");
        std::process::exit(1);
    });
}

/// It listens where the wallpaper does, says yes to everything, and hands on what it was told.
fn wallpaper() -> Receiver<Value> {
    let listener = UnixListener::bind(paths::socket("wallpaper").unwrap()).unwrap();
    let (tell, told) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tell = tell.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(&stream).lines().map_while(Result::ok) {
                    let _ = tell.send(serde_json::from_str(&line).unwrap());
                    let _ = (&stream).write_all(b"{\"ok\":true}\n");
                }
            });
        }
    });
    told
}

fn launcher() {
    end_in_time();
    let told = wallpaper();
    let (engine, _events) = launcher_assembly::start().unwrap_or_else(|e| panic!("{e}"));
    drop(std::panic::take_hook()); // Its own hides the messages below.

    // For plugins. Not whether there is a battery: that is for the computer to say.
    let battery = engine.request("device.battery", &Value::Null).unwrap();
    assert!(battery.is_null() || battery["level"].as_u64().is_some_and(|n| n <= 100) && battery["charging"].is_boolean());
    let network = engine.request("device.network", &Value::Null).unwrap();
    assert!(network["online"].is_boolean() && network["metered"].is_null());
    assert_eq!(engine.request("reminders", &Value::Null), Ok(json!([])));
    let no = engine.request("reminders.add", &Value::Null).unwrap_err();
    assert!(!no.contains("nobody here has"), "{no}");

    // From a plugin to the wallpaper: always all that there are, so that it forgets the others. How many messages it took.
    let arrives = |want: Value| {
        for n in 1.. {
            let message = loop {
                let message = told.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|_| panic!("the wallpaper never hears {want}"));
                if message["do"] == "values" {
                    break message;
                }
            };
            if message["values"] == want {
                return n;
            }
        }
        unreachable!()
    };
    engine.give("tides.high", Some(0.5));
    arrives(json!({ "tides.high": 0.5 }));
    engine.give("tides.low", Some(1.0));
    arrives(json!({ "tides.high": 0.5, "tides.low": 1.0 }));
    engine.give("tides.high", None);
    arrives(json!({ "tides.low": 1.0 }));
    // Many in a short time are a few messages, and the last number arrives although nothing comes after it.
    let start = Instant::now();
    (0..20_000).for_each(|n| engine.give("tides.low", Some(n as f32)));
    let messages = arrives(json!({ "tides.low": 19_999.0 }));
    let most = start.elapsed().as_millis() / 100 + 2;
    assert!(messages <= most, "{messages} messages, and {most} were allowed");
    engine.end();
    println!("all of it");
}

#[test]
fn each_question_has_an_answer() {
    if std::env::var_os("ASKED_LAUNCHER").is_some() {
        return launcher();
    }
    let home: PathBuf = std::env::temp_dir().join(format!("asked-{}", std::process::id()));
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["each_question_has_an_answer", "--exact", "--nocapture"]).env_clear();
    command.env("ASKED_LAUNCHER", "1").env("WAYLAND_DISPLAY", "asked").env("PATH", "");
    command.env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nowhere").env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nowhere");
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
        std::fs::create_dir_all(home.join(dir)).unwrap();
        command.env(name, home.join(dir));
    }
    let out = command.output().unwrap();
    let _ = std::fs::remove_dir_all(&home);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && text.contains("all of it"), "{text}{}", String::from_utf8_lossy(&out.stderr));
}
