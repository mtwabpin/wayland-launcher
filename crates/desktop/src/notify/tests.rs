//! Tests with a notification server on a bus of their own.
use super::*;
use crate::testing::TestBus;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, channel};
use std::time::Instant;

#[derive(Debug, PartialEq)]
enum Seen {
    Shown { app: String, title: String, text: String, actions: Vec<String>, timeout: i32 },
    Closed(u32),
}

struct Server {
    can: Vec<&'static str>,
    seen: mpsc::Sender<Seen>,
    hangs: bool,
    last: AtomicU32,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    fn get_capabilities(&self) -> Vec<&str> {
        self.can.clone()
    }
    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        app: String,
        _replaces: u32,
        _icon: String,
        title: String,
        text: String,
        actions: Vec<String>,
        _hints: HashMap<String, zbus::OwnedVariant>,
        timeout: i32,
    ) -> u32 {
        if self.hangs {
            std::future::pending::<()>().await;
        }
        self.seen.send(Seen::Shown { app, title, text, actions, timeout }).unwrap();
        self.last.fetch_add(1, Ordering::Relaxed) + 1
    }
    fn close_notification(&self, id: u32) {
        self.seen.send(Seen::Closed(id)).unwrap();
    }
}

fn server(bus: &TestBus, can: &[&'static str], hangs: bool) -> (Connection, mpsc::Receiver<Seen>) {
    let (sender, seen) = channel();
    (bus.serve(SERVICE, PATH, Server { can: can.into(), seen: sender, hangs, last: AtomicU32::new(0) }), seen)
}

/// Another program on the bus.
struct Stranger;
#[zbus::interface(name = "test.Stranger")]
impl Stranger {}

/// What `work` does, on a thread of its own as in the launcher.
struct Notifier {
    queue: Sender<Job>,
    press: Press,
    pressed: mpsc::Receiver<String>,
}

impl Notifier {
    fn new(bus: &TestBus) -> Notifier {
        let (queue, jobs) = bounded(WAITING);
        let (again, buses) = (queue.downgrade(), bus.buses());
        std::thread::spawn(move || zbus::block_on(work(&|| buses.clone(), jobs, again, Duration::from_millis(10))));
        let (sender, pressed) = channel();
        Notifier { queue, press: Arc::new(move |line| sender.send(line.into()).unwrap()), pressed }
    }
    fn show(&self, title: &str, buttons: &[(&str, &str)]) {
        let buttons = buttons.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        self.queue.send_blocking(Job::Show(Note { title: title.into(), text: "text".into(), buttons, press: self.press.clone() })).unwrap();
    }
    /// Shows one without buttons and waits for it: everything before has been dealt with then.
    fn settle(&self, seen: &mpsc::Receiver<Seen>) {
        self.show("settle", &[]);
        while !matches!(seen.recv_timeout(Duration::from_secs(10)).unwrap(), Seen::Shown { title, .. } if title == "settle") {}
    }
}

fn say(from: &Connection, signal: &str, body: &(impl serde::Serialize + zbus::DynamicType)) {
    zbus::block_on(from.emit_signal(None::<&str>, PATH, SERVICE, signal, body)).unwrap();
}
/// How many programs are on the bus.
fn guests(ask: &Connection) -> usize {
    const BUS: &str = "org.freedesktop.DBus";
    let names = zbus::block_on(ask.call_method(Some(BUS), "/org/freedesktop/DBus", Some(BUS), "ListNames", &())).unwrap();
    names.body().deserialize::<Vec<String>>().unwrap().iter().filter(|n| n.starts_with(':')).count()
}
fn wait(until: impl Fn() -> bool) {
    let start = Instant::now();
    while !until() {
        assert!(start.elapsed() < Duration::from_secs(10), "waited too long");
        std::thread::sleep(Duration::from_millis(5));
    }
}

const SNOOZE: &[(&str, &str)] = &[("In 10 minutes", "remind snooze #1 10m"), ("Done", "remind done #1")];

#[test]
fn a_button_runs_its_line_once() {
    let bus = TestBus::start();
    let (server, seen) = server(&bus, &["body", "actions"], false);
    let (stranger, notifier) = (bus.serve("test.Stranger", "/", Stranger), Notifier::new(&bus));
    let alone = guests(&server);
    notifier.show("Tea", SNOOZE);
    let Seen::Shown { title, actions, .. } = seen.recv().unwrap() else { panic!() };
    assert_eq!((title.as_str(), actions.join(",").as_str()), ("Tea", "0,In 10 minutes,1,Done"));
    // Somebody else's notification, buttons that aren't there, and a program that only says so.
    say(&server, "ActionInvoked", &(7u32, "0"));
    for key in ["2", "default", "-1", "", "remind done #1"] {
        say(&server, "ActionInvoked", &(1u32, key));
    }
    say(&server, "ActionInvoked", &"nonsense");
    say(&stranger, "ActionInvoked", &(1u32, "0"));
    say(&stranger, "NotificationClosed", &(1u32, 2u32));
    notifier.settle(&seen);
    assert!(notifier.pressed.try_recv().is_err());
    say(&server, "ActionInvoked", &(1u32, "1"));
    assert_eq!(notifier.pressed.recv_timeout(Duration::from_secs(10)).unwrap(), "remind done #1");
    // Nothing is left to press, so there is no connection any more, and another press does nothing.
    wait(|| guests(&server) == alone);
    say(&server, "ActionInvoked", &(1u32, "0"));
    notifier.settle(&seen);
    assert!(notifier.pressed.try_recv().is_err());
}

#[test]
fn one_that_is_closed_is_forgotten() {
    let bus = TestBus::start();
    let (server, seen) = server(&bus, &["actions"], false);
    let (notifier, alone) = (Notifier::new(&bus), guests(&server));
    notifier.show("Tea", SNOOZE);
    notifier.show("Rent", &[("Done", "remind done #2")]);
    notifier.settle(&seen);
    say(&server, "NotificationClosed", &(1u32, 1u32));
    say(&server, "ActionInvoked", &(1u32, "0"));
    notifier.settle(&seen);
    assert!(notifier.pressed.try_recv().is_err());
    assert_eq!(guests(&server), alone + 1);
    say(&server, "NotificationClosed", &(2u32, 1u32));
    wait(|| guests(&server) == alone);
}

#[test]
fn a_server_without_buttons() {
    let bus = TestBus::start();
    let (server, seen) = server(&bus, &["body"], false);
    let (notifier, alone) = (Notifier::new(&bus), guests(&server));
    notifier.show("Tea", SNOOZE);
    assert!(matches!(seen.recv().unwrap(), Seen::Shown { actions, .. } if actions.is_empty()));
    wait(|| guests(&server) == alone);
}

/// It counts from 1 again, and what it says is about its own notifications.
#[test]
fn a_new_server() {
    let bus = TestBus::start();
    let (first, seen) = server(&bus, &["actions"], false);
    let notifier = Notifier::new(&bus);
    notifier.show("Tea", SNOOZE);
    notifier.settle(&seen);
    drop(first);
    let (second, seen) = server(&bus, &["actions"], false);
    say(&second, "ActionInvoked", &(1u32, "0"));
    notifier.show("Rent", &[("Done", "remind done #2")]);
    notifier.settle(&seen);
    assert!(notifier.pressed.try_recv().is_err());
    say(&second, "ActionInvoked", &(1u32, "0"));
    assert_eq!(notifier.pressed.recv_timeout(Duration::from_secs(10)).unwrap(), "remind done #2");
}

/// The next ring of an alarm takes the place of the one before. And of very many, only the newest are remembered.
#[test]
fn again_and_again() {
    let bus = TestBus::start();
    let (server, seen) = server(&bus, &["actions"], false);
    let notifier = Notifier::new(&bus);
    notifier.show("Wake up", SNOOZE);
    notifier.show("Wake up", SNOOZE);
    let seen_now: Vec<Seen> = (0..3).map(|_| seen.recv_timeout(Duration::from_secs(10)).unwrap()).collect();
    assert!(matches!(seen_now[..], [Seen::Shown { .. }, Seen::Closed(1), Seen::Shown { .. }]), "{seen_now:?}");
    for i in 0..OPEN {
        notifier.show("More", &[("Done", &format!("remind done #{i}"))]);
    }
    notifier.settle(&seen);
    say(&server, "ActionInvoked", &(2u32, "0"));
    say(&server, "ActionInvoked", &(3u32, "0"));
    assert_eq!(notifier.pressed.recv_timeout(Duration::from_secs(10)).unwrap(), "remind done #0");
}

#[test]
fn a_day_is_enough() {
    let bus = TestBus::start();
    let (_server, _seen) = server(&bus, &["actions"], false);
    let (queue, _jobs) = bounded(1);
    zbus::block_on(async {
        let mut open = None;
        let buttons = vec![("Done".to_string(), "x".to_string())];
        let note = Note { title: "Tea".into(), text: String::new(), buttons, press: Arc::new(|_| ()) };
        show(&mut open, &bus.buses(), &note, &queue.downgrade()).await.unwrap();
        let mut open = open.unwrap();
        open.forget(now() + FORGET - 60_000);
        assert_eq!(open.notes.len(), 1);
        open.forget(now() + FORGET);
        assert_eq!(open.notes.len(), 0);
    });
}

/// At login the launcher is there first.
#[test]
fn the_server_comes_later() {
    let bus = TestBus::start();
    let notifier = Notifier::new(&bus);
    notifier.show("Tea", SNOOZE);
    std::thread::sleep(Duration::from_millis(30));
    let (_server, seen) = server(&bus, &[], false);
    assert!(matches!(seen.recv_timeout(Duration::from_secs(10)), Ok(Seen::Shown { title, .. }) if title == "Tea"));
}

/// One notification without buttons, as most are.
fn plain(buses: &Buses, title: &str, text: &str) -> zbus::Result<()> {
    let (queue, _jobs) = bounded(1);
    let note = Note { title: title.into(), text: text.into(), buttons: vec![], press: Arc::new(|_| ()) };
    zbus::block_on(show(&mut None, buses, &note, &queue.downgrade()))
}

#[test]
fn arrives_as_it_was_written() {
    for (can, expected) in [
        (&["body", "body-markup"][..], "1 &lt; 2 &amp; &lt;b&gt;bold&lt;/b&gt;\nsecond    line"),
        (&["body"], "1 < 2 & <b>bold</b>\nsecond    line"),
    ] {
        let bus = TestBus::start();
        let (_server, seen) = server(&bus, can, false);
        plain(&bus.buses(), "Tea\u{0} is\n ready", "1 < 2 & <b>bold</b>\r\nsecond\tline\u{1b}\u{202e}").unwrap();
        let (app, title, text) = (NAME.into(), "Tea is ready".into(), expected.into());
        assert_eq!(seen.recv().unwrap(), Seen::Shown { app, title, text, actions: vec![], timeout: -1 });
        plain(&bus.buses(), "", &"ä".repeat(100_000)).unwrap();
        assert!(matches!(seen.recv().unwrap(), Seen::Shown { text, .. } if text.chars().count() == 2001));
    }
}

#[test]
fn complaints_say_nothing_about_the_text() {
    const AGAIN: &str = "TEST_COMPLAINTS";
    if std::env::var_os(AGAIN).is_some() {
        (0..1000).for_each(|_| notify_with("xyzzy", "plugh", &[("frotz".into(), "remind done #1".into())], |_| ()));
        return std::thread::sleep(Duration::from_millis(500));
    }
    // Another process, because the test program keeps this one's stderr.
    let mut again = Command::new(std::env::current_exe().unwrap());
    again.args(["--exact", "notify::tests::complaints_say_nothing_about_the_text", "--nocapture"]);
    let said = String::from_utf8(again.env(AGAIN, "").output().unwrap().stderr).unwrap();
    assert!(["can't show a notification: ", "too many"].iter().all(|part| said.contains(part)), "{said}");
    assert!(!["xyzzy", "plugh", "frotz"].iter().any(|word| said.contains(word)), "{said}");
}

#[test]
fn nobody_at_home() {
    let start = Instant::now();
    plain(&Buses::current(), "a", "b").unwrap_err();
    let bus = TestBus::start();
    assert!(nobody_there(&plain(&bus.buses(), "a", "b").unwrap_err()));
    let gone = Buses { session: Some("unix:path=/nowhere/bus".into()), ..bus.buses() };
    assert!(!nobody_there(&plain(&gone, "a", "b").unwrap_err()));
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());

    let (_server, _seen) = server(&bus, &[], true);
    let start = Instant::now();
    plain(&Buses { patience: Duration::from_millis(200), ..bus.buses() }, "a", "b").unwrap_err();
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    // The one for everybody else doesn't even wait for that.
    let start = Instant::now();
    (0..1000).for_each(|_| notify("a", "b"));
    assert!(start.elapsed() < Duration::from_millis(500), "{:?}", start.elapsed());
}
