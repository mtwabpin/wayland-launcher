//! The session and the computer: lock, log out, suspend, reboot, power off, battery, brightness, power profile.
use crate::bus::{Bus, Buses, explain};
use crate::controls::{Group, percent, row};
use launcher_core::entry::clean;
use launcher_core::{Action, Block, Call, Choice, Engine, Entry, Event, Item, Output, Source, State};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};
use zbus::{OwnedObjectPath, OwnedVariant};

const LOGIN: &str = "org.freedesktop.login1";
const MANAGER: (&str, &str, &str) = (LOGIN, "/org/freedesktop/login1", "org.freedesktop.login1.Manager");
/// The session the caller belongs to, or the user's graphical one when a systemd service calls.
const SESSION: (&str, &str, &str) = (LOGIN, "/org/freedesktop/login1/session/auto", "org.freedesktop.login1.Session");
const UPOWER: &str = "org.freedesktop.UPower";
const BATTERY: &str = "org.freedesktop.UPower.Device";
/// The new name and the old one.
const PROFILES: [(&str, &str, &str); 2] = [
    ("org.freedesktop.UPower.PowerProfiles", "/org/freedesktop/UPower/PowerProfiles", "org.freedesktop.UPower.PowerProfiles"),
    ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles", "net.hadess.PowerProfiles"),
];

/// What asks first: the command, the question, and what Enter does then.
const FINAL: [(&str, &str, &str); 3] = [
    ("logout", "Log out now?", "log out"),
    ("reboot", "Restart the computer now?", "restart"),
    ("poweroff", "Switch the computer off now?", "switch off"),
];
/// Above everything else.
const SCORE: i32 = 5000;
/// A question counts this long.
const VALID: Duration = Duration::from_secs(10);
/// An Enter that comes sooner after the question appeared is a double tap or a key held down.
const TOO_SOON: Duration = Duration::from_millis(500);
/// Enter empties the prompt while its line starts, and so does Esc. This long it may have been Enter.
const STARTS: Duration = Duration::from_secs(2);

struct Question {
    name: String,
    at: Instant,
    /// Since when it is among the results.
    seen: Option<Instant>,
    /// Since when the prompt is empty again.
    left: Option<Instant>,
}

impl Question {
    fn open(&self) -> bool {
        self.at.elapsed() < VALID && self.left.is_none_or(|at| at.elapsed() < STARTS)
    }
}

pub struct Session {
    buses: Buses,
    /// Where the kernel lists screens that can be dimmed.
    backlights: PathBuf,
    question: Arc<Mutex<Option<Question>>>,
    engine: OnceLock<Weak<Engine>>,
}

impl Session {
    pub fn new(buses: &Buses) -> Session {
        Session { buses: buses.clone(), backlights: "/sys/class/backlight".into(), question: Arc::default(), engine: OnceLock::new() }
    }

    /// Whether to do it now. "poweroff" only asks and puts "poweroff now" into the prompt, so that a second Enter does it. The question
    /// comes first however the line got here: typed as a whole, from an alias, a plugin, or behind "&&".
    fn sure(&self, call: &Call, out: &Output) -> Result<bool, String> {
        let engine = self.engine.get().and_then(Weak::upgrade).ok_or("The launcher is ending")?;
        let alone = match call.rest.trim() {
            "" => false,
            "now" => {
                let whole = |e: &Entry| e.state == State::Running && e.source == Source::User && e.input == call.line;
                engine.log(None, 100).iter().any(whole)
            }
            _ => return Err(format!("“{0}” takes nothing after it. Write {0}", call.name)),
        };
        let mut question = self.question.lock().unwrap();
        let open = question.take().filter(|q| alone && q.name == call.name && q.open());
        if open.as_ref().is_some_and(|q| q.seen.is_some_and(|at| at.elapsed() >= TOO_SOON)) {
            return Ok(true);
        }
        // Without a word when Enter came too soon: the question just stays.
        *question = Some(Question { name: call.name.clone(), at: Instant::now(), seen: None, left: None });
        drop(question);
        if open.is_none() {
            let what = FINAL.iter().find(|f| f.0 == call.name).map_or("", |f| f.1);
            out.text(&format!("{what} Unsaved work is lost. A second Enter in the window does it"));
            self.expire(&engine);
        }
        engine.send(Event::Fill(format!("{} now", call.name)));
        Ok(false)
    }

    /// Lets the row with the question go when its time is over.
    fn expire(&self, engine: &Arc<Engine>) {
        let (question, engine) = (self.question.clone(), Arc::downgrade(engine));
        let wait = move || {
            loop {
                let Some(at) = question.lock().unwrap().as_ref().map(|q| q.at) else { return };
                match VALID.checked_sub(at.elapsed()) {
                    Some(left) => std::thread::sleep(left + Duration::from_millis(1)),
                    None => break,
                }
            }
            if let Some(engine) = engine.upgrade() {
                engine.search_again();
            }
        };
        // Without the thread it ends all the same, only its row stays until the next key.
        let _ = std::thread::Builder::new().name("question".into()).spawn(wait);
    }

    /// Something that logind does for the whole computer.
    fn power(&self, method: &str, what: &str, out: &Output) -> Result<(), String> {
        let can: String = self.login(async |bus| bus.call(MANAGER, &format!("Can{method}"), &()).await)?;
        match can.as_str() {
            "na" => return Err(format!("This computer can't {what}")),
            "no" => return Err(format!("You aren't allowed to let this computer {what}")),
            _ => {}
        }
        // "true": it may ask for a password, and typing that takes a while.
        let patient = Buses { patience: Duration::from_secs(60), ..self.buses.clone() };
        patient.on_system::<()>(async |bus| bus.call(MANAGER, method, &true).await).map_err(|e| login_says(&e))?;
        out.text(&format!("Asked the computer to {what}"));
        Ok(())
    }

    fn login<T>(&self, work: impl AsyncFnOnce(Bus) -> zbus::Result<T>) -> Result<T, String> {
        self.buses.on_system(work).map_err(|e| login_says(&e))
    }

    fn lock(&self, out: &Output) -> Result<(), String> {
        self.login::<()>(async |bus| bus.call(SESSION, "Lock", &()).await)?;
        out.text("Asked the session to lock");
        // It is the lock screen that says so. Not all of them do.
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end && !out.stopped() {
            let locked = self.login(async |bus| bus.properties(SESSION).await)?.get::<bool>("LockedHint");
            if locked == Some(true) {
                self.hide();
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        out.dim("No lock screen has answered. If the screen isn't locked, set one up that listens to systemd, or an alias: alias lock = $ swaylock");
        Ok(())
    }

    fn hide(&self) {
        if let Some(engine) = self.engine.get().and_then(Weak::upgrade) {
            engine.send(Event::Hide);
        }
    }

    fn battery(&self, out: &Output) -> Result<(), String> {
        let found = self.buses.on_system(async |bus| {
            let main = bus.properties((UPOWER, "/org/freedesktop/UPower/devices/DisplayDevice", BATTERY)).await?;
            let all: Vec<OwnedObjectPath> = bus.call((UPOWER, "/org/freedesktop/UPower", UPOWER), "EnumerateDevices", &()).await?;
            let mut others = vec![];
            for path in all {
                // One may just have gone.
                let Ok(device) = bus.properties((UPOWER, path.as_str(), BATTERY)).await else { continue };
                // Mice and headsets. What powers the computer is in the first one.
                if device.get("PowerSupply") == Some(false) && device.get("IsPresent") != Some(false) {
                    others.push(device);
                }
            }
            Ok((main, others))
        });
        let (main, others) = found.map_err(|e| explain("The battery service (UPower)", &e))?;
        let level = |d: &crate::bus::Properties| d.number("Percentage").unwrap_or_default().clamp(0.0, 100.0).round() as u32;
        let present = main.get("IsPresent") == Some(true);
        if present {
            let time = |name: &str| main.number(name).filter(|s| *s >= 60.0).map(|s| s as u64);
            let more = match (main.get::<u32>("State"), time("TimeToEmpty"), time("TimeToFull")) {
                (Some(1), _, Some(full)) => format!(", full in {}", hours(full)),
                (Some(1), ..) => ", charging".into(),
                (Some(2 | 6), Some(empty), _) => format!(", {} left", hours(empty)),
                (Some(2 | 6), ..) => ", in use".into(),
                (Some(4), ..) => ", full".into(),
                (Some(5), ..) => ", plugged in, not charging".into(),
                _ => String::new(),
            };
            let level = level(&main);
            out.block(Block::Progress { value: level as f32 / 100.0, label: format!("Battery: {level} %{more}") });
        }
        for device in &others {
            let name: String = device.get("Model").filter(|m: &String| !m.trim().is_empty()).unwrap_or_else(|| "Another device".into());
            out.text(&format!("{}: {} %", clean(&name).trim(), level(device)));
        }
        if present || !others.is_empty() { Ok(()) } else { Err("This computer has no battery".into()) }
    }

    fn brightness(&self, text: &str, out: &Output) -> Result<(), String> {
        let screen = self.screen().ok_or("This computer has no screen whose brightness can be changed here")?;
        let mut now = screen.now;
        if !text.is_empty() {
            // Never quite dark: nobody could see how to undo it.
            let wanted = percent(text, now).ok_or("Write a brightness from 1 to 100, or a step such as +10 or -10")?.max(1);
            let raw = ((screen.most as u64 * wanted as u64).div_ceil(100) as u32).min(screen.most);
            self.login::<()>(async |bus| bus.call(SESSION, "SetBrightness", &("backlight", &screen.name, raw)).await)?;
            now = self.screen().map_or(wanted, |s| s.now);
        }
        out.block(Block::Progress { value: now as f32 / 100.0, label: format!("Brightness: {now} %") });
        Ok(())
    }

    /// The built-in screen. Where the kernel has several for it, its documentation says to prefer them in this order.
    fn screen(&self) -> Option<Screen> {
        let order = |kind: &str| ["firmware", "platform", "raw"].iter().position(|k| *k == kind).unwrap_or(9);
        let screens = fs::read_dir(&self.backlights).ok()?.flatten().filter_map(|entry| {
            let read = |file: &str| fs::read_to_string(entry.path().join(file)).ok().map(|t| t.trim().to_string());
            let most: u32 = read("max_brightness")?.parse().ok().filter(|m| *m > 0)?;
            let now: u32 = read("brightness")?.parse().ok()?;
            let now = (now.min(most) as u64 * 100 / most as u64) as u32;
            Some((order(&read("type").unwrap_or_default()), Screen { name: entry.file_name().into_string().ok()?, most, now }))
        });
        screens.min_by(|a, b| (a.0, &a.1.name).cmp(&(b.0, &b.1.name))).map(|s| s.1)
    }

    fn profile(&self, text: &str, out: &Output) -> Result<(), String> {
        let found = self.buses.on_system(async |bus| {
            let mut last = None;
            for place in PROFILES {
                match bus.properties(place).await {
                    Ok(properties) => return Ok((place, properties)),
                    Err(e) => last = Some(e),
                }
            }
            Err(last.expect("there are two"))
        });
        let (place, properties) = found.map_err(|e| explain("The service for power profiles (power-profiles-daemon)", &e))?;
        let known: Vec<String> = properties
            .get::<Vec<HashMap<String, OwnedVariant>>>("Profiles")
            .unwrap_or_default()
            .into_iter()
            .filter_map(|mut p| p.remove("Profile")?.try_into().ok())
            .collect();
        let active: String = properties.get("ActiveProfile").unwrap_or_default();
        if text.is_empty() {
            let item = |name: &String| Item { title: readable(name), ..row("profile", name, if *name == active { "in use" } else { "" }.into()) };
            out.block(Block::List(known.iter().map(item).collect()));
            return Ok(());
        }
        let small = text.to_lowercase().replace(' ', "-");
        let wanted = known.iter().find(|name| name.starts_with(&small)).or_else(|| known.iter().find(|name| name.contains(&small)));
        let wanted = wanted.ok_or_else(|| format!("There is no power profile “{text}”. There are: {}", known.join(", ")))?;
        let set = self.buses.on_system(async |bus| bus.set(place, "ActiveProfile", wanted.as_str().into()).await);
        set.map_err(|e| explain("The service for power profiles", &e))?;
        out.text(&format!("Power profile: {}", readable(wanted)));
        Ok(())
    }
}

/// Which of the final things a line would do: "poweroff now".
fn final_word(line: &str) -> Option<(&'static str, &'static str, &'static str)> {
    let (name, rest) = line.trim().split_once(char::is_whitespace)?;
    FINAL.into_iter().find(|f| f.0 == name && rest.trim() == "now")
}

fn login_says(error: &zbus::Error) -> String {
    explain("The login service (systemd-logind)", error)
}

struct Screen {
    name: String,
    most: u32,
    /// In percent.
    now: u32,
}

fn hours(seconds: u64) -> String {
    match (seconds / 3600, seconds / 60 % 60) {
        (0, m) => format!("{m} min"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// "power-saver" is Power saver.
fn readable(name: &str) -> String {
    let mut letters = name.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect::<String>()).unwrap_or_default().replace('-', " ")
}

impl Group for Session {
    fn start(&self, engine: &Weak<Engine>) {
        let _ = self.engine.set(engine.clone());
    }

    /// Up and Enter must not come near switching the computer off.
    fn keeps(&self, line: &str) -> bool {
        final_word(line).is_none()
    }

    /// The question that `sure` asked.
    fn search(&self, text: &str) -> Vec<Item> {
        let mut question = self.question.lock().unwrap();
        let Some(asked) = question.as_mut() else { return vec![] };
        let Some((name, title, enter)) = final_word(text).filter(|f| f.0 == asked.name && asked.left.is_none()) else {
            match asked.seen {
                // On its way into the prompt.
                None => {}
                Some(_) if text.is_empty() => drop(asked.left.get_or_insert_with(Instant::now)),
                Some(_) => *question = None,
            }
            return vec![];
        };
        if !asked.open() {
            return vec![];
        }
        asked.seen.get_or_insert_with(Instant::now);
        let about = format!("Unsaved work is lost. Enter: {enter}");
        let item = row(name, "", about);
        vec![Item { score: SCORE, title: title.into(), action: Action::Run(text.into()), choice: Choice::Careful, ..item }]
    }
    fn closed(&self) {
        *self.question.lock().unwrap() = None;
    }

    fn commands(&self) -> &[(&str, &str, &str)] {
        &[
            ("lock", "", "Lock the screen"),
            ("suspend", "", "Let the computer sleep"),
            ("logout", "", "Log out and close everything"),
            ("reboot", "", "Restart the computer"),
            ("poweroff", "", "Shut the computer down"),
            ("battery", "", "How full the battery is"),
            ("brightness", "[<1 to 100, +10 or -10>]", "How bright the screen is, or change it"),
            ("profile", "[<name>]", "Power profile: save power, or be fast"),
        ]
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let text = call.args.join(" ");
        match call.name.as_str() {
            "lock" => self.lock(out),
            "suspend" => self.power("Suspend", "sleep", out).map(|()| self.hide()),
            "logout" if self.sure(call, out)? => self.login(async |bus| bus.call(SESSION, "Terminate", &()).await),
            "reboot" if self.sure(call, out)? => self.power("Reboot", "restart", out),
            "poweroff" if self.sure(call, out)? => self.power("PowerOff", "switch off", out),
            "battery" => self.battery(out),
            "brightness" => self.brightness(&text, out),
            "profile" => self.profile(&text, out),
            // The question was asked.
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Desk, TestBus, run};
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

    /// The window: it searches for what is in the prompt, empties the prompt with Enter, and does what the engine says.
    struct Screen(Desk, Asked);

    impl Screen {
        fn new(bus: &TestBus, asked: &Asked) -> Screen {
            Screen(Desk::new(Session::new(&bus.buses()), &[("off", "poweroff now"), ("bye", "lock && logout now")]), asked.clone())
        }
        /// The question, when it is the first row for this text.
        fn shows(&self, text: &str) -> String {
            question(self.0.search(text))
        }
        /// Enter with this text in the prompt. Gives the question that stands there afterwards.
        fn enter(&self, line: &str) -> String {
            self.0.filled();
            self.0.search("");
            self.0.run(line, Source::User);
            self.0.filled().last().map(|text| self.shows(text)).unwrap_or_default()
        }
        /// What logind was asked for since the last time.
        fn asked(&self) -> Vec<String> {
            std::mem::take(&mut *self.1.lock().unwrap())
        }
    }
    fn question(rows: Vec<Item>) -> String {
        rows.first().filter(|i| i.title.ends_with(" now?")).map(|i| format!("{} {}", i.title, i.subtitle)).unwrap_or_default()
    }
    const QUESTION: &str = "Switch the computer off now? Unsaved work is lost. Enter: switch off";

    #[test]
    fn a_second_enter_does_it() {
        let bus = TestBus::start();
        let (_login, asked) = login(&bus, "yes", false, PathBuf::new());
        let screen = Screen::new(&bus, &asked);
        for (line, method) in [("poweroff", "poweroff true"), ("reboot", "reboot true"), ("logout", "terminate")] {
            assert_eq!(screen.shows(line), "");
            assert!(screen.enter(line).contains(" now? Unsaved work is lost. Enter: "));
            a_moment();
            assert_eq!(screen.enter(&format!("{line} now")), "");
            assert_eq!(screen.asked(), [method]);
        }
        screen.enter("poweroff");
        let item = screen.0.search("poweroff now").remove(0);
        assert_eq!((item.action, item.choice), (Action::Run("poweroff now".into()), Choice::Careful));
        assert_eq!(screen.0.run("poweroff tomorrow", Source::User).state, State::Failed("“poweroff” takes nothing after it. Write poweroff".into()));
        let kept = screen.0.0.history(100);
        assert!(kept.contains(&"poweroff".into()) && !kept.iter().any(|l| l.ends_with("now")), "{kept:?}");
    }

    #[test]
    fn a_fast_second_enter_does_nothing() {
        let bus = TestBus::start();
        let (_login, asked) = login(&bus, "yes", false, PathBuf::new());
        let screen = Screen::new(&bus, &asked);
        // Before the window has the question.
        let said = |line: &str| screen.0.run(line, Source::User).text();
        assert_eq!(said("poweroff"), "Switch the computer off now? Unsaved work is lost. A second Enter in the window does it");
        a_moment();
        assert_eq!(said("poweroff now"), "");
        // A key that is held down for longer than the question has to be seen.
        let start = Instant::now();
        while start.elapsed() < TOO_SOON * 2 {
            assert_eq!(screen.enter("poweroff now"), QUESTION);
        }
        assert!(screen.asked().is_empty());
        // The first one after a pause is meant.
        a_moment();
        screen.enter("poweroff now");
        assert_eq!(screen.asked(), ["poweroff true"]);
    }

    #[test]
    fn asks_however_the_line_got_there() {
        let bus = TestBus::start();
        let (_login, asked) = login(&bus, "yes", false, PathBuf::new());
        let screen = Screen::new(&bus, &asked);
        for line in ["off", "bye", "lock && poweroff now", "poweroff now", "poweroff && poweroff now"] {
            // Also with an open question about something else to say yes to.
            screen.enter("reboot");
            a_moment();
            screen.shows(line);
            assert!(screen.enter(line).contains(" now? Unsaved work is lost."), "{line}");
            a_moment();
        }
        screen.0.run("poweroff now", Source::Plugin { id: "p".into(), why: "every minute".into() });
        assert_eq!(screen.asked(), ["lock", "lock"]);
    }

    #[test]
    fn the_question_ends() {
        let bus = TestBus::start();
        let (_login, asked) = login(&bus, "yes", false, PathBuf::new());
        let screen = Screen::new(&bus, &asked);
        let ways: [(&str, &dyn Fn()); 3] = [
            ("other text", &|| drop(screen.shows("poweroff no"))),
            ("Esc", &|| drop(screen.shows(""))),
            ("hiding", &|| {
                screen.0.0.closed();
                // The providers hear it on another thread.
                a_moment();
            }),
        ];
        for (way, end) in ways {
            assert_eq!(screen.enter("poweroff"), QUESTION);
            a_moment();
            end();
            assert_eq!(screen.shows("poweroff now"), "", "{way}");
            assert_eq!(screen.enter("poweroff now"), QUESTION, "{way}");
            assert!(screen.asked().is_empty(), "{way}");
            screen.shows("something else");
        }
        // After ten seconds its row goes by itself, and Enter asks again.
        assert_eq!(screen.enter("poweroff"), QUESTION);
        assert_eq!(question(screen.0.next_results()), "");
        assert_eq!(screen.enter("poweroff now"), QUESTION);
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
        assert_eq!(run(&Session::new(&bus.buses()), "suspend").unwrap_err(), "The login service (systemd-logind) isn't available on this computer");
        assert_eq!(run(&Session::new(&bus.buses()), "battery").unwrap_err(), "The battery service (UPower) isn't available on this computer");
        assert!(run(&Session::new(&bus.buses()), "profile").unwrap_err().ends_with("isn't available on this computer"));
        assert_eq!(run(&Session::new(&Buses::current()), "lock").unwrap_err(), "The login service (systemd-logind) can't be reached: there is no message bus");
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
        assert_eq!(run(&session, "profile turbo").unwrap_err(), "There is no power profile “turbo”. There are: power-saver, balanced, performance");
    }
}
