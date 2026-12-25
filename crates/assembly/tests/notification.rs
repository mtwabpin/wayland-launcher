//! A reminder goes off, and a button of its notification sets it again. The whole launcher runs here as a program of its own, beside a stand-in for
//! the notification server on a message bus that only the two of them know.
use launcher_core::{Event, State};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

const BUS: &str = "NOTIFICATION_BUS";
const PATH: &str = "/org/freedesktop/Notifications";
const SERVICE: &str = "org.freedesktop.Notifications";

struct Server(Sender<Vec<String>>);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    fn get_capabilities(&self) -> Vec<&str> {
        vec!["body", "actions"]
    }
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        _app: String,
        _replaces: u32,
        _icon: String,
        title: String,
        _text: String,
        actions: Vec<String>,
        _hints: HashMap<String, zbus::OwnedVariant>,
        _timeout: i32,
    ) -> u32 {
        self.0.send([vec![title], actions].concat()).unwrap();
        7
    }
}

/// The launcher itself. It says what `reminders` shows once there is one again.
fn launcher() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(30));
        println!("it hangs");
        std::process::exit(1);
    });
    let (engine, events) = launcher_assembly::start().unwrap_or_else(|e| panic!("{e}"));
    drop(std::panic::take_hook()); // Its own hides the messages below.
    engine.submit("remind in 1 s tea").unwrap();
    let mut asked = None;
    while let Ok(event) = events.recv_blocking() {
        launcher_assembly::outside(&event, &engine);
        match event {
            Event::Notify { .. } => asked = engine.submit("reminders"),
            Event::Entry(e) if Some(e.id) == asked && e.state == State::Done => {
                if e.text().starts_with("Tea") {
                    println!("[{}]", e.text());
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
                asked = engine.submit("reminders");
            }
            _ => {}
        }
    }
    let lines: Vec<String> = engine.log(None, 1000).into_iter().map(|e| e.input).filter(|line| line != "reminders").collect();
    println!("{lines:?} {:?}", engine.history(9).into_iter().filter(|line| line != "reminders").collect::<Vec<_>>());
    engine.end();
}

struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn bus(dir: &Path) -> (Daemon, String) {
    // Without a folder for services: the usual configuration would start the user's programs when somebody asks for their names.
    let config = format!(
        r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><listen>unix:path={}/bus</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>"#,
        dir.display()
    );
    std::fs::write(dir.join("bus.conf"), config).unwrap();
    let mut daemon = Command::new("dbus-daemon");
    daemon.arg(format!("--config-file={}", dir.join("bus.conf").display()));
    daemon.args(["--nofork", "--nopidfile", "--nosyslog", "--print-address=1"]).env_clear().stdin(Stdio::null()).stdout(Stdio::piped());
    let mut daemon = Daemon(daemon.spawn().expect("this test needs the program dbus-daemon"));
    let mut address = String::new();
    BufReader::new(daemon.0.stdout.as_mut().unwrap()).read_line(&mut address).unwrap();
    assert!(address.starts_with(&format!("unix:path={}/bus", dir.display())), "not the bus of this test: {address}");
    (daemon, address.trim().into())
}

#[test]
fn a_button_sets_it_again() {
    if std::env::var_os(BUS).is_some() {
        return launcher();
    }
    let home = std::env::temp_dir().join(format!("notification-{}", std::process::id()));
    for dir in ["run", "etc", "config/launcher"] {
        std::fs::create_dir_all(home.join(dir)).unwrap();
    }
    std::fs::write(home.join("config/launcher/config.toml"), "plugins = false\n").unwrap();
    let (_daemon, address) = bus(&home);
    let (sender, shown) = channel();
    let server = zbus::connection::Builder::address(address.as_str()).name(SERVICE).serve_at(PATH, Server(sender));
    let server = zbus::block_on(server.build()).unwrap();

    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["a_button_sets_it_again", "--exact", "--nocapture"]).env_clear().stdout(Stdio::piped()).stderr(Stdio::piped());
    command.env(BUS, "1").env("DBUS_SESSION_BUS_ADDRESS", &address).env("DBUS_SYSTEM_BUS_ADDRESS", &address).env("WAYLAND_DISPLAY", "off");
    for (name, dir) in [("HOME", ""), ("TMPDIR", ""), ("XDG_RUNTIME_DIR", "run"), ("XDG_CONFIG_DIRS", "etc"), ("XDG_DATA_DIRS", "etc")] {
        command.env(name, home.join(dir));
    }
    for (name, dir) in [("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data"), ("XDG_STATE_HOME", "state"), ("XDG_CACHE_HOME", "cache")]
    {
        command.env(name, home.join(dir));
    }
    let start = Instant::now();
    let launcher = command.spawn().unwrap();
    let actions = shown.recv_timeout(Duration::from_secs(25)).expect("no notification");
    assert_eq!(actions, ["Tea", "0", "In 10 minutes", "1", "In an hour", "2", "Done"]);
    zbus::block_on(server.emit_signal(None::<&str>, PATH, SERVICE, "ActionInvoked", &(7u32, "1"))).unwrap();
    let out = launcher.wait_with_output().unwrap();
    let said = [out.stdout, out.stderr].map(|s| String::from_utf8_lossy(&s).into_owned()).concat();
    // It is there again, and the line of the button is neither in the log nor in the history.
    assert!(said.contains("[Tea]"), "{:?}: {said}", start.elapsed());
    let line = "remind in 1 s tea";
    assert!(said.contains(&format!("[\"{line}\", \"{line}\"] [\"{line}\"]")), "{said}");
    std::fs::remove_dir_all(&home).unwrap();
}
