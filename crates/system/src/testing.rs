//! A folder for one test, gone at its end.
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

pub struct Folder(PathBuf);

/// Tests run beside each other, and two of them may have the same name.
static NUMBER: AtomicU32 = AtomicU32::new(0);

impl Folder {
    pub fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("system-{}-{}-{name}", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }
    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    pub fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Folder {
    pub fn world(&self) -> crate::world::World {
        crate::world::World::of(self.0.clone())
    }
}

/// A message bus for one test. It knows nothing that it could start.
pub struct Bus {
    daemon: std::process::Child,
    pub address: String,
}

impl Bus {
    pub fn start(t: &Folder) -> Bus {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><listen>unix:path={}</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>"#,
            t.path("bus").display()
        );
        let config = t.file("bus.conf", &config);
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile", "--nosyslog", "--print-address=1"])
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .expect("this test needs the program dbus-daemon");
        let mut address = String::new();
        BufReader::new(daemon.stdout.as_mut().unwrap()).read_line(&mut address).unwrap();
        Bus { daemon, address: address.trim().into() }
    }
    /// A pretended service. It is there until the connection is dropped.
    pub fn serve(&self, name: &str, path: &str, service: impl zbus::object_server::Interface) -> zbus::Connection {
        let builder = zbus::connection::Builder::address(self.address.as_str()).name(name.to_string()).serve_at(path.to_string(), service);
        zbus::block_on(builder.build()).unwrap()
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = (self.daemon.kill(), self.daemon.wait());
    }
}
