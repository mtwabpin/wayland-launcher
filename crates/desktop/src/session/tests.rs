//! Tests with a pretended logind and UPower on a message bus of their own. Nothing here can reach the real ones.
use super::*;
use crate::testing::{Desk, TestBus, run};
use launcher_core::ipc::{Connection, Request, Response};
use launcher_core::{Entry, State, server};
use std::os::unix::fs::DirBuilderExt;
use std::process::Command;
use zbus::fdo;

type Asked = Arc<Mutex<Vec<String>>>;

/// A pretended logind. Nothing here ever talks to another one: `TestBus` checks that its address is its own.
#[derive(Clone)]
struct Login {
    can: &'static str,
    busy: bool,
    asked: Asked,
}
struct LoginSession {
    backlight: PathBuf,
    locked: bool,
    asked: Asked,
}

impl Login {
    fn note(&self, what: String) -> fdo::Result<()> {
        if self.busy {
            return Err(fdo::Error::Failed("There's already a shutdown or sleep operation in progress".into()));
        }
        self.asked.lock().unwrap().push(what);
        Ok(())
    }
}

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Login {
    fn can_power_off(&self) -> String {
        self.can.into()
    }
    fn can_reboot(&self) -> String {
        self.can.into()
    }
    fn can_suspend(&self) -> String {
        self.can.into()
    }
    fn power_off(&self, interactive: bool) -> fdo::Result<()> {
        self.note(format!("poweroff {interactive}"))
    }
    fn reboot(&self, interactive: bool) -> fdo::Result<()> {
        self.note(format!("reboot {interactive}"))
    }
    fn suspend(&self, interactive: bool) -> fdo::Result<()> {
        self.note(format!("suspend {interactive}"))
    }
}

#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl LoginSession {
    fn lock(&mut self) {
        self.asked.lock().unwrap().push("lock".into());
        self.locked = true;
    }
    fn terminate(&self) {
        self.asked.lock().unwrap().push("terminate".into());
    }
    fn set_brightness(&self, subsystem: &str, name: &str, value: u32) {
        assert_eq!(subsystem, "backlight");
        fs::write(self.backlight.join(name).join("brightness"), format!("{value}\n")).unwrap();
    }
    #[zbus(property)]
    fn locked_hint(&self) -> bool {
        self.locked
    }
}

fn login(bus: &TestBus, can: &'static str, busy: bool, backlight: PathBuf) -> (zbus::Connection, Asked) {
    let asked = Asked::default();
    let (manager, session) = (Login { can, busy, asked: asked.clone() }, LoginSession { backlight, locked: false, asked: asked.clone() });
    (bus.host(LOGIN, |b| b.serve_at(MANAGER.1, manager).serve_at(SESSION.1, session)), asked)
}

fn a_moment() {
    std::thread::sleep(TOO_SOON + Duration::from_millis(50));
}

/// The window: it searches for what is in the prompt, puts there what the engine says, and Enter goes to the first row.
struct Screen(Desk, Asked);

impl Screen {
    fn new(bus: &TestBus, asked: &Asked) -> Screen {
        Screen(Desk::new(Session::new(&bus.buses()), &[("x", "reboot now"), ("bye", "lock && logout now")]), asked.clone())
    }
    /// The question, when it is the first row for this text.
    fn shows(&self, text: &str) -> Option<Item> {
        self.0.search(text).into_iter().next().filter(|i| i.choice == Choice::Careful)
    }
    /// Runs a line. Gives the question that stands in the prompt afterwards.
    fn runs(&self, line: &str) -> Item {
        self.0.filled();
        self.0.run(line, Source::User);
        let filled = self.0.filled();
        self.shows(filled.last().unwrap_or_else(|| panic!("no question after {line}"))).unwrap()
    }
    /// What logind was asked for since the last time.
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.1.lock().unwrap())
    }
}

#[test]
fn a_second_enter_does_it() {
    let bus = TestBus::start();
    let (_login, asked) = login(&bus, "yes", false, PathBuf::new());
    let screen = Screen::new(&bus, &asked);
    for (line, title, enter, method, says) in [
        ("poweroff", "Switch the computer off now?", "switch off", "poweroff true", "Asked the computer to switch off"),
        ("reboot", "Restart the computer now?", "restart", "reboot true", "Asked the computer to restart"),
        ("logout", "Log out now?", "log out", "terminate", "Asked the session to end"),
    ] {
        assert!(screen.shows(line).is_none());
        let row = screen.runs(line);
        assert_eq!((row.title.as_str(), row.subtitle), (title, format!("Unsaved work is lost. Enter: {enter}")));
        a_moment();
        let row = screen.shows(&format!("{line} now")).unwrap();
        let before = screen.0.0.log(None, 1)[0].id;
        screen.0.0.activate(&row, 0, Default::default());
        let done = |e: &Entry| e.id > before && e.state != State::Running;
        let entry = (0..1000).find_map(|_| {
            std::thread::sleep(Duration::from_millis(5));
            screen.0.0.log(None, 1).into_iter().find(done)
        });
        assert_eq!(entry.map(|e| (e.input.clone(), e.state.clone(), e.text())), Some((line.into(), State::Done, says.into())));
        assert_eq!(screen.asked(), [method]);
        assert_eq!(screen.0.filled(), [""]);
        assert_eq!(screen.0.enter(&row), Err(OVER.into()), "only once");
        assert!(screen.asked().is_empty());
    }
    assert_eq!(
        screen.0.run("poweroff tomorrow", Source::User).state,
        State::Failed("“poweroff” takes nothing after it. Write poweroff".into())
    );
    screen.runs("poweroff now");
    let kept = screen.0.0.history(100);
    assert!(kept.contains(&"poweroff".into()) && !kept.iter().any(|l| l.ends_with("now")), "{kept:?}");
}

#[test]
fn a_fast_second_enter_does_nothing() {
    let bus = TestBus::start();
    let (_login, asked) = login(&bus, "yes", false, PathBuf::new());
    let screen = Screen::new(&bus, &asked);
    // Before the window has the question, Enter runs the line that stands there.
    let said = |line: &str| screen.0.run(line, Source::User).text();
    assert_eq!(said("poweroff"), "Switch the computer off now? Unsaved work is lost. A second Enter in the window does it");
    a_moment();
    assert_eq!(said("poweroff now"), "");
    // Then again and again, for longer than the question has to be seen.
    let row = screen.shows("poweroff now").unwrap();
    let start = Instant::now();
    while start.elapsed() < TOO_SOON * 2 {
        assert_eq!(screen.0.enter(&row), Ok(After::Stay));
    }
    assert!(screen.asked().is_empty());
    // The first one after a pause is meant.
    a_moment();
    assert_eq!(screen.0.enter(&row), Ok(After::Stay));
    assert_eq!(screen.asked(), ["poweroff true"]);
}

#[test]
fn a_line_only_asks() {
    let bus = TestBus::start();
    let (_login, asked) = login(&bus, "yes", false, PathBuf::new());
    let screen = Screen::new(&bus, &asked);
    for (line, name) in [("reboot now", "reboot"), ("x", "reboot"), ("lock && reboot now", "reboot"), ("bye", "logout")] {
        for open in [name, "poweroff"] {
            screen.runs(open);
            a_moment();
            screen.runs(line);
        }
    }
    for source in [Source::Plugin { id: "p".into(), why: "every minute".into() }, Source::Timer] {
        screen.runs("reboot");
        a_moment();
        screen.0.run("reboot now", source);
    }
    assert_eq!(screen.asked(), ["lock"; 4]);
}

/// As `launcher run` does it.
#[test]
fn a_line_through_the_socket_only_asks() {
    // The socket's folder comes from the environment, and that can be set only for another process.
    const FOLDER: &str = "TEST_RUNTIME_FOLDER";
    let Some(folder) = std::env::var_os(FOLDER) else {
        let folder = std::env::temp_dir().join(format!("socket-{}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&folder).unwrap();
        let mut again = Command::new(std::env::current_exe().unwrap());
        again.args(["--exact", "session::tests::a_line_through_the_socket_only_asks", "--nocapture"]);
        let done = again.env(FOLDER, &folder).env("XDG_RUNTIME_DIR", &folder).env("WAYLAND_DISPLAY", "test").status().unwrap();
        fs::remove_dir_all(&folder).unwrap();
        assert!(done.success());
        return;
    };
    assert_eq!(std::env::var_os("XDG_RUNTIME_DIR"), Some(folder), "this could be the user's own folder");
    let bus = TestBus::start();
    let (_login, asked) = login(&bus, "yes", false, PathBuf::new());
    let screen = Screen::new(&bus, &asked);
    server::start(server::claim("").unwrap(), &screen.0.0).unwrap();
    let outside = || {
        let request = Request::Run { line: "reboot now".into(), wait: true, token: None };
        let answer: Response = Connection::open("").unwrap().ask(&request, Some(Duration::from_secs(10))).unwrap();
        (answer.text, screen.asked())
    };
    // With a question that Enter could answer, and just after Esc.
    screen.runs("reboot");
    a_moment();
    let open = outside();
    screen.runs("reboot");
    a_moment();
    screen.0.search("");
    let escaped = outside();
    let asks = ("Restart the computer now? Unsaved work is lost. A second Enter in the window does it".to_string(), vec![]);
    assert_eq!([open, escaped], [asks.clone(), asks]);
    screen.0.0.end();
}

#[test]
fn the_question_ends() {
    let bus = TestBus::start();
    let (_login, asked) = login(&bus, "yes", false, PathBuf::new());
    let screen = Screen::new(&bus, &asked);
    let ways: [(&str, &dyn Fn()); 4] = [
        ("other text", &|| drop(screen.0.search("poweroff no"))),
        ("Esc", &|| drop(screen.0.search(""))),
        // Also when it loses the focus.
        ("hiding the window", &|| {
            screen.0.0.closed();
            // The providers hear it on another thread.
            a_moment();
        }),
        ("a newer question", &|| {
            screen.runs("poweroff now");
            a_moment();
        }),
    ];
    for (way, end) in ways {
        let row = screen.runs("poweroff");
        a_moment();
        end();
        assert_eq!(screen.0.enter(&row), Err(OVER.into()), "{way}");
        assert_eq!(screen.shows("poweroff now").is_some(), way == "a newer question", "{way}");
    }
    // After ten seconds its row goes by itself.
    let row = screen.runs("poweroff");
    assert!(screen.0.next_results().iter().all(|i| i.choice != Choice::Careful));
    assert_eq!(screen.0.enter(&row), Err(OVER.into()));
    assert!(screen.asked().is_empty());
}

#[test]
fn what_logind_says() {
    for (can, busy, said) in [
        ("na", false, "This computer can't sleep"),
        ("no", false, "You aren't allowed to let this computer sleep"),
        ("yes", true, "The login service (systemd-logind) refused: There's already a shutdown or sleep operation in progress"),
    ] {
        let bus = TestBus::start();
        let (_login, asked) = login(&bus, can, busy, PathBuf::new());
        assert_eq!(run(&Session::new(&bus.buses()), "suspend").unwrap_err(), said);
        assert!(asked.lock().unwrap().is_empty());
    }
    let bus = TestBus::start();
    assert_eq!(
        run(&Session::new(&bus.buses()), "suspend").unwrap_err(),
        "The login service (systemd-logind) isn't available on this computer"
    );
    assert_eq!(run(&Session::new(&bus.buses()), "battery").unwrap_err(), "The battery service (UPower) isn't available on this computer");
    assert!(run(&Session::new(&bus.buses()), "profile").unwrap_err().ends_with("isn't available on this computer"));
    assert_eq!(
        run(&Session::new(&Buses::current()), "lock").unwrap_err(),
        "The login service (systemd-logind) can't be reached: there is no message bus"
    );
}

#[test]
fn brightness() {
    let bus = TestBus::start();
    let folder = std::env::temp_dir().join(format!("backlight-{}", std::process::id()));
    let screen = |name: &str, files: &[(&str, &str)]| {
        fs::create_dir_all(folder.join(name)).unwrap();
        files.iter().for_each(|(file, text)| fs::write(folder.join(name).join(file), text).unwrap());
    };
    let (_login, _) = login(&bus, "yes", false, folder.clone());
    let session = Session { backlights: folder.clone(), ..Session::new(&bus.buses()) };
    let shown = |line: &str| {
        let desk = Desk::new(Session { backlights: folder.clone(), ..Session::new(&bus.buses()) }, &[]);
        match &desk.run(line, Source::User).blocks[..] {
            [Block::Progress { label, .. }] => label.clone(),
            other => format!("{other:?}"),
        }
    };
    assert!(run(&session, "brightness").unwrap_err().starts_with("This computer has no screen"));
    screen("a_broken", &[("max_brightness", "0"), ("brightness", "0")]);
    screen("b_raw", &[("max_brightness", "100"), ("brightness", "7"), ("type", "raw\n")]);
    screen("c_firmware", &[("max_brightness", "65535\n"), ("brightness", "32768\n"), ("type", "firmware\n")]);
    assert_eq!(shown("brightness"), "Brightness: 50 %");
    for (wanted, get) in [("30", 30), ("+15", 45), ("-100", 1), ("0", 1), ("100%", 100), ("+1", 100)] {
        assert_eq!(shown(&format!("brightness {wanted}")), format!("Brightness: {get} %"), "{wanted}");
    }
    assert!(run(&session, "brightness full").unwrap_err().starts_with("Write a brightness"));
    fs::remove_dir_all(&folder).unwrap();
}

#[derive(Default)]
struct Power(Vec<&'static str>);
#[zbus::interface(name = "org.freedesktop.UPower")]
impl Power {
    fn enumerate_devices(&self) -> Vec<OwnedObjectPath> {
        self.0.iter().map(|p| OwnedObjectPath::try_from(*p).unwrap()).collect()
    }
}
#[derive(Default)]
struct Cell {
    present: bool,
    supply: bool,
    level: f64,
    state: u32,
    left: i64,
    full_in: i64,
    model: &'static str,
}
#[zbus::interface(name = "org.freedesktop.UPower.Device")]
impl Cell {
    #[zbus(property)]
    fn is_present(&self) -> bool {
        self.present
    }
    #[zbus(property)]
    fn power_supply(&self) -> bool {
        self.supply
    }
    #[zbus(property)]
    fn percentage(&self) -> f64 {
        self.level
    }
    #[zbus(property)]
    fn state(&self) -> u32 {
        self.state
    }
    #[zbus(property)]
    fn time_to_empty(&self) -> i64 {
        self.left
    }
    #[zbus(property)]
    fn time_to_full(&self) -> i64 {
        self.full_in
    }
    #[zbus(property)]
    fn model(&self) -> &str {
        self.model
    }
}

#[test]
fn battery() {
    const MAIN: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
    let shown = |main: Cell, mouse: bool| {
        let bus = TestBus::start();
        let power = Power(if mouse { vec!["/a/laptop", "/a/gone", "/a/mouse"] } else { vec!["/a/laptop"] });
        let _upower = bus.host(UPOWER, |b| {
            let mouse = Cell { present: true, level: 61.4, model: " Fast\u{202e} mouse\n", ..Default::default() };
            let laptop = Cell { present: true, supply: true, level: 3.0, ..Default::default() };
            b.serve_at("/org/freedesktop/UPower", power).serve_at(MAIN, main).serve_at("/a/mouse", mouse).serve_at("/a/laptop", laptop)
        });
        let desk = Desk::new(Session::new(&bus.buses()), &[]);
        let text = |b: &Block| match b {
            Block::Progress { label, value } => format!("{label} ({value})"),
            Block::Text(lines) => lines.iter().map(|l| l.text()).collect(),
            other => format!("{other:?}"),
        };
        desk.run("battery", Source::User).blocks.iter().map(text).collect::<Vec<_>>()
    };
    let cell = |level, state| Cell { present: true, supply: true, level, state, ..Default::default() };
    assert_eq!(shown(Cell { left: 11_100, ..cell(42.3, 2) }, true), ["Battery: 42 %, 3 h 5 min left (0.42)", "Fast mouse: 61 %"]);
    assert_eq!(shown(Cell { full_in: 1500, ..cell(80.0, 1) }, false), ["Battery: 80 %, full in 25 min (0.8)"]);
    assert_eq!(shown(cell(100.0, 4), false), ["Battery: 100 %, full (1)"]);
    assert_eq!(shown(cell(f64::NAN, 77), false), ["Battery: 0 % (0)"]);
    assert_eq!(shown(Cell::default(), false), ["This computer has no battery"]);
}

struct Profiles(String);
#[zbus::interface(name = "net.hadess.PowerProfiles")]
impl Profiles {
    #[zbus(property)]
    fn active_profile(&self) -> &str {
        &self.0
    }
    #[zbus(property)]
    fn set_active_profile(&mut self, name: String) {
        self.0 = name;
    }
    #[zbus(property)]
    fn profiles(&self) -> Vec<HashMap<String, zbus::Variant<'static>>> {
        let profile = |name: &'static str| [("Profile".to_string(), name.into()), ("Driver".to_string(), "x".into())].into();
        ["power-saver", "balanced", "performance"].map(profile).into()
    }
}

#[test]
fn power_profiles() {
    let bus = TestBus::start();
    let _old = bus.serve(PROFILES[1].0, PROFILES[1].1, Profiles("balanced".into()));
    let session = Session::new(&bus.buses());
    assert_eq!(run(&session, "profile").unwrap(), "Power saver\nBalanced\nPerformance");
    assert_eq!(run(&session, "profile power").unwrap(), "Power profile: Power saver");
    assert_eq!(run(&session, "profile \"performance\"").unwrap(), "Power profile: Performance");
    assert_eq!(
        run(&session, "profile turbo").unwrap_err(),
        "There is no power profile “turbo”. There are: power-saver, balanced, performance"
    );
}
