//! A message bus of its own for each test. Nothing here can start a service or knows the user's bus.
use crate::bus::Buses;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use zbus::Connection;
use zbus::connection::Builder;

pub struct TestBus {
    daemon: Child,
    dir: PathBuf,
    address: String,
}

impl TestBus {
    pub fn start() -> TestBus {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("bus-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&dir).unwrap();
        // Without a folder for services: the usual configuration would start the user's programs when somebody asks for their names.
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><listen>unix:path={}/bus</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>"#,
            dir.display()
        );
        std::fs::write(dir.join("config"), config).unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", dir.join("config").display()))
            .args(["--nofork", "--nopidfile", "--nosyslog", "--print-address=1"])
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .expect("these tests need the program dbus-daemon");
        let mut address = String::new();
        BufReader::new(daemon.stdout.as_mut().unwrap()).read_line(&mut address).unwrap();
        let bus = TestBus { daemon, dir, address: address.trim().into() };
        bus.check();
        bus
    }

    fn check(&self) {
        assert!(self.address.starts_with(&format!("unix:path={}/bus", self.dir.display())), "not the bus of this test: {}", self.address);
    }

    /// The same one stands in for both.
    pub fn buses(&self) -> Buses {
        self.check();
        Buses { session: Some(self.address.clone()), system: Some(self.address.clone()), patience: Duration::from_secs(5) }
    }

    /// A pretended service. It is there until the connection is dropped.
    pub fn serve(&self, name: &str, path: &str, service: impl zbus::object_server::Interface) -> Connection {
        self.check();
        let (name, path) = (name.to_string(), path.to_string());
        let builder = Builder::address(self.address.as_str()).name(name).serve_at(path, service);
        zbus::block_on(builder.build()).unwrap()
    }
}

impl Drop for TestBus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
