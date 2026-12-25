//! A message bus of its own for each test. Nothing here can start a service or knows the user's bus.
use crate::bus::Buses;
use crate::controls::{Controls, Group};
use launcher_core::config::Config;
use launcher_core::{Action, After, Call, Engine, Entry, Event, Item, Provider, Source, State, store::Memory};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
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
        self.host(name, |b| b.serve_at(path.to_string(), service))
    }
    /// The same with several objects.
    pub fn host(&self, name: &str, add: impl FnOnce(Builder<'static>) -> Builder<'static>) -> Connection {
        self.check();
        let builder = add(Builder::address(self.address.as_str()).name(name.to_string()));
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

/// Runs a command as the engine would, and gives the text it left in the log.
pub fn run(group: &impl Group, line: &str) -> Result<String, String> {
    let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
    let args = if rest.starts_with('"') {
        vec![rest[1..rest.len() - 1].replace("\\\"", "\"")]
    } else {
        rest.split_whitespace().map(String::from).collect()
    };
    let call = Call { line: line.into(), name: name.into(), args, rest: rest.into(), ..Call::default() };
    let (engine, _events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
    let out = engine.entry(line, Source::User);
    group.run(&call, &out)?;
    engine.finish(&out, Ok(()));
    Ok(engine.log(None, 1).first().map(Entry::text).unwrap_or_default())
}

/// An engine with one group of commands.
pub struct Desk(pub Arc<Engine>, async_channel::Receiver<Event>, Arc<Controls>);

impl Desk {
    pub fn new(group: impl Group, aliases: &[(&str, &str)]) -> Desk {
        let aliases = aliases.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let config = Config { aliases, ..Default::default() };
        let controls = Arc::new(Controls(vec![Box::new(group)]));
        let (engine, events) = Engine::new(config, Arc::new(Memory::default()), vec![controls.clone()]);
        Desk(engine, events, controls)
    }
    pub fn run(&self, line: &str, source: Source) -> Entry {
        let id = self.0.submit_from(line, source).unwrap();
        loop {
            let entry = self.0.log(None, 100).into_iter().find(|e| e.id == id).unwrap();
            if entry.state != State::Running {
                return entry;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    /// What Enter on this item does, without a thread of its own.
    pub fn enter(&self, item: &Item) -> Result<After, String> {
        let Action::Activate(data) = &item.action else { panic!("{item:?} runs a line") };
        self.2.activate(data, &Default::default())
    }
    /// All results for a text.
    pub fn search(&self, text: &str) -> Vec<Item> {
        let number = self.0.search(text);
        loop {
            if let Event::Results { search, items, whole: true } = self.1.recv_blocking().unwrap()
                && search == number
            {
                return items;
            }
        }
    }
    /// What comes for the same text later, without asking.
    pub fn next_results(&self) -> Vec<Item> {
        loop {
            if let Event::Results { items, whole: true, .. } = self.1.recv_blocking().unwrap() {
                return items;
            }
        }
    }
    /// What was put into the prompt since the last time.
    pub fn filled(&self) -> Vec<String> {
        std::iter::from_fn(|| self.1.try_recv().ok()).filter_map(|e| if let Event::Fill(text) = e { Some(text) } else { None }).collect()
    }
}

/// A file that pretended programs write to.
pub struct Log(PathBuf);

impl Log {
    pub fn new() -> Log {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        Log(std::env::temp_dir().join(format!("log-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))))
    }
    pub fn path(&self) -> &std::path::Path {
        &self.0
    }
    /// What was written since the last time.
    pub fn take(&self) -> String {
        let text = std::fs::read_to_string(&self.0).unwrap_or_default();
        let _ = std::fs::remove_file(&self.0);
        text
    }
}

impl Drop for Log {
    fn drop(&mut self) {
        self.take();
    }
}
