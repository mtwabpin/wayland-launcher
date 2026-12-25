//! The session and the computer: lock, log out, suspend, reboot, power off, battery, brightness, power profile.
use crate::bus::{Bus, Buses, explain};
use crate::controls::{Group, percent, row};
use launcher_core::entry::clean;
use launcher_core::{Action, After, Block, Call, Choice, Engine, Event, Item, Output, Source};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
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
/// An Enter that comes sooner after the question appeared is a double tap. The window has a rule of its own, which also ignores a key that is
/// held down.
const TOO_SOON: Duration = Duration::from_millis(500);
const OVER: &str = "Nothing was done, the question was over. Write the command again to see it";

struct Question {
    /// Only the row that asks this one can answer it.
    number: u64,
    name: String,
    at: Instant,
    /// Since when it is among the results.
    seen: Option<Instant>,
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

    /// Only asks, and puts "poweroff now" into the prompt, where the question is the first result. No line does more than that, whoever sends
    /// it. Only that row does.
    fn ask(&self, call: &Call, out: &Output) -> Result<(), String> {
        let engine = self.engine()?;
        if !matches!(call.rest.trim(), "" | "now") {
            return Err(format!("“{0}” takes nothing after it. Write {0}", call.name));
        }
        static NUMBER: AtomicU64 = AtomicU64::new(1);
        let new = Question { number: NUMBER.fetch_add(1, Ordering::Relaxed), name: call.name.clone(), at: Instant::now(), seen: None };
        let old = self.question.lock().unwrap().replace(new);
        // Without a word when Enter came before the question was there: it just stays.
        if !old.is_some_and(|q| q.name == call.name && q.seen.is_none() && q.at.elapsed() < VALID) {
            let what = FINAL.iter().find(|f| f.0 == call.name).map_or("", |f| f.1);
            out.text(&format!("{what} Unsaved work is lost. A second Enter in the window does it"));
            self.expire(&engine);
        }
        engine.send(Event::Fill(format!("{} now", call.name)));
        Ok(())
    }

    fn do_it(&self, name: &str, out: &Output) -> Result<(), String> {
        match name {
            "logout" => {
                self.login::<()>(async |bus| bus.call(SESSION, "Terminate", &()).await).map(|()| out.text("Asked the session to end"))
            }
            "reboot" => self.power("Reboot", "restart", out),
            _ => self.power("PowerOff", "switch off", out),
        }
    }

    fn engine(&self) -> Result<Arc<Engine>, String> {
        self.engine.get().and_then(Weak::upgrade).ok_or("The launcher is ending".into())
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
        if let Ok(engine) = self.engine() {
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
            let item =
                |name: &String| Item { title: readable(name), ..row("profile", name, if *name == active { "in use" } else { "" }.into()) };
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

    /// The question that `ask` asked.
    fn search(&self, text: &str) -> Vec<Item> {
        let mut question = self.question.lock().unwrap();
        let Some(asked) = question.as_mut() else { return vec![] };
        let Some((name, title, enter)) = final_word(text).filter(|f| f.0 == asked.name) else {
            // One that nobody has seen is on its way into the prompt.
            if asked.seen.is_some() {
                *question = None;
            }
            return vec![];
        };
        if asked.at.elapsed() >= VALID {
            return vec![];
        }
        asked.seen.get_or_insert_with(Instant::now);
        let (action, about) = (Action::Activate(json!({ "question": asked.number })), format!("Unsaved work is lost. Enter: {enter}"));
        vec![Item { score: SCORE, title: title.into(), action, choice: Choice::Careful, ..row(name, "", about) }]
    }
    /// The answer.
    fn activate(&self, data: &Value) -> Option<Result<After, String>> {
        let number = data["question"].as_u64()?;
        let mut question = self.question.lock().unwrap();
        let Some(asked) = question.as_mut().filter(|q| q.number == number && q.at.elapsed() < VALID) else { return Some(Err(OVER.into())) };
        // Too soon: the question stays, and the wait begins again.
        if asked.seen.replace(Instant::now()).is_none_or(|at| at.elapsed() < TOO_SOON) {
            return Some(Ok(After::Stay));
        }
        let name = question.take()?.name;
        drop(question);
        let engine = match self.engine() {
            Ok(engine) => engine,
            Err(why) => return Some(Err(why)),
        };
        engine.send(Event::Fill(String::new()));
        let out = engine.entry(&name, Source::User);
        engine.finish(&out, self.do_it(&name, &out));
        Some(Ok(After::Stay))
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
            "logout" | "reboot" | "poweroff" => self.ask(call, out),
            "battery" => self.battery(out),
            "brightness" => self.brightness(&text, out),
            _ => self.profile(&text, out),
        }
    }
}

#[cfg(test)]
mod tests;
