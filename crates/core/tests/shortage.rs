//! What happens when the system has nothing left to give. Each test runs itself again as a process of its own, because it changes limits.
use launcher_core::{Action, Activation, After, Engine, Event, Icon, Item, Kind, Page, PageEvent, Provider, State, store::Memory};
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
use serde_json::Value;
use std::fs::OpenOptions;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

/// True in the process of its own.
fn alone(name: &str) -> bool {
    if std::env::var_os("ALONE").is_some() {
        return true;
    }
    let full = OpenOptions::new().write(true).open("/dev/full").unwrap();
    let out = Command::new(std::env::current_exe().unwrap())
        .args([name, "--exact", "--nocapture"])
        .env("ALONE", "1")
        .stderr(Stdio::from(full))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    false
}

struct Some_(Sender<PageEvent>);
impl Provider for Some_ {
    fn id(&self) -> &str {
        "some"
    }
    fn activate(&self, _: &Value, _: &Activation) -> Result<After, String> {
        Ok(After::Hide)
    }
    fn page_event(&self, _: u64, event: PageEvent, _: &Activation) {
        self.0.send(event).unwrap();
    }
}

#[test]
fn no_room_for_threads() {
    if !alone("no_room_for_threads") {
        return;
    }
    let (tell, told) = channel();
    let (engine, events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Some_(tell))]);
    let item = Item {
        id: String::new(),
        title: "Thing".into(),
        subtitle: String::new(),
        icon: Icon::None,
        kind: Kind::App,
        matched: vec![],
        score: 0,
        action: Action::Activate(Value::Null),
        more: vec![],
        choice: Default::default(),
        provider: "some".into(),
    };
    let page = Page { provider: "some".into(), ..Page::default() };
    let before = getrlimit(Resource::Nproc);
    setrlimit(Resource::Nproc, Rlimit { current: Some(1), ..before }).unwrap();
    assert!(std::thread::Builder::new().spawn(|| ()).is_err(), "the test itself doesn't work here");
    engine.opened();
    engine.activate(&item, 0, Activation::default());
    let id = engine.submit("some line").unwrap();
    engine.page_event(&page, PageEvent::Tab(1));
    engine.closed();
    let failed: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|e| match e {
            Event::Entry(e) if matches!(&e.state, State::Failed(why) if why.contains("thread")) => Some((e.id, e.input.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(failed, [(id - 1, "Thing".to_string()), (id, "some line".into())]);

    setrlimit(Resource::Nproc, before).unwrap();
    engine.page_event(&page, PageEvent::Tab(2));
    let next = || told.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!([next(), next()], [PageEvent::Tab(1), PageEvent::Tab(2)]);
}

#[test]
fn stderr_on_a_full_disk() {
    if alone("stderr_on_a_full_disk") {
        launcher_core::complain("nobody hears this");
    }
}
