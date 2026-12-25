//! "timer 10m tea", "remind 15:30 call", "stopwatch". They survive a restart of the launcher or the computer.
//!
//! A reminder is for a time on the clock. A timer is for a length of time: when the clock is set, it still takes as long as it was asked to.
use crate::dates::{self, Length, short_length};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use launcher_core::{Action, Block, Engine, Event, Icon, Item, Kind, Line, Output, Source, Tone, complain, entry::clean};
use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use rustix::time::{
    ClockId, Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, clock_gettime, timerfd_create, timerfd_settime,
};
use serde::{Deserialize, Serialize};
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock, Weak};

const MOST: usize = 100;
/// A name isn't a novel.
const LONGEST_NAME: usize = 200;
/// Later than this, it says how late it is.
const LATE: i64 = 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum What {
    Timer,
    Reminder,
    Stopwatch,
}

/// All times in milliseconds, on the clock since 1970.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Saved {
    id: u64,
    what: What,
    name: String,
    /// The line that was typed.
    line: String,
    start: i64,
    /// For a stopwatch the same as `start`.
    due: i64,
    /// This file is the only one that may hold it: nothing about it goes into the log on the disk.
    #[serde(default)]
    private: bool,
}

impl Saved {
    /// An entry about it that didn't start from its line.
    fn entry(&self, engine: &Engine) -> Output {
        if self.private { engine.private_entry(&self.line, Source::Timer) } else { engine.entry(&self.line, Source::Timer) }
    }
}

struct Pending {
    saved: Saved,
    /// `due` on a clock that nobody sets and that goes on while the computer sleeps.
    steady: i64,
    live: Option<Live>,
}

/// Its entry in the log, counting while the window is open. Dropping `_done` ends the entry.
struct Live {
    out: Output,
    /// The count, with a line of small type after it. Other commands of the same line may have written before it.
    block: usize,
    _done: Sender<()>,
}

#[derive(Clone, Copy)]
struct Clock {
    wall: i64,
    steady: i64,
}

impl Clock {
    fn now() -> Clock {
        let read = |id| {
            let t = clock_gettime(id);
            t.tv_sec * 1000 + t.tv_nsec / 1_000_000
        };
        Clock { wall: read(ClockId::Realtime), steady: read(ClockId::Boottime) }
    }
}

#[derive(Default)]
struct List {
    pending: Vec<Pending>,
    last_id: u64,
}

impl List {
    fn add(&mut self, mut saved: Saved, clock: Clock) -> u64 {
        self.last_id += 1;
        saved.id = self.last_id;
        self.pending.push(Pending { steady: clock.steady + saved.due - clock.wall, saved, live: None });
        self.last_id
    }

    /// Take out what is due. Also moves the times of timers along when somebody has set the clock, and tells if there is something to save.
    fn due(&mut self, clock: Clock) -> (Vec<Pending>, bool) {
        let mut changed = false;
        for p in self.pending.iter_mut().filter(|p| p.saved.what != What::Reminder) {
            let due = clock.wall + p.steady - clock.steady;
            // The two clocks always differ a little.
            if (due - p.saved.due).abs() > 1000 {
                p.saved.start += due - p.saved.due;
                p.saved.due = due;
                changed = true;
            }
        }
        let (fired, rest): (Vec<_>, Vec<_>) = self.pending.drain(..).partition(|p| p.saved.what != What::Stopwatch && p.left(clock) <= 0);
        self.pending = rest;
        changed |= !fired.is_empty();
        (fired, changed)
    }
}

impl Pending {
    /// Until it is due. Below 0 for a stopwatch: that long it has been going.
    fn left(&self, clock: Clock) -> i64 {
        match self.saved.what {
            What::Reminder => self.saved.due - clock.wall,
            _ => self.steady - clock.steady,
        }
    }

    /// "9:59", what the log shows now.
    fn count(&self, clock: Clock) -> String {
        let left = self.left(clock);
        let seconds = if self.saved.what == What::Stopwatch { -left / 1000 } else { (left + 999) / 1000 };
        digits(seconds.max(0))
    }

    fn title(&self) -> String {
        if !self.saved.name.is_empty() {
            return self.saved.name.clone();
        }
        match self.saved.what {
            What::Timer => format!("{} timer", self.length()),
            What::Reminder => "Reminder".into(),
            What::Stopwatch => "Stopwatch".into(),
        }
    }

    fn length(&self) -> String {
        short_length((self.saved.due - self.saved.start + 500) / 1000)
    }
}

/// 3725 becomes 1:02:05
fn digits(seconds: i64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// "15:30", with the day when it isn't today.
fn at(time: i64, clock: Clock) -> String {
    let zoned = |ms| Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned_datetime(TimeZone::system());
    let (then, now) = (zoned(time), zoned(clock.wall));
    match (then.date() - now.date()).get_days() {
        0 => then.strftime("%H:%M").to_string(),
        1 => then.strftime("%H:%M tomorrow").to_string(),
        -1 => then.strftime("%H:%M yesterday").to_string(),
        _ => then.strftime("%H:%M on %A %-d %B %Y").to_string(),
    }
}

fn capital(text: &str) -> String {
    let mut rest = text.chars();
    rest.next().into_iter().flat_map(char::to_uppercase).chain(rest).collect()
}

fn plain(text: &str, tone: Tone) -> Block {
    Block::Text(vec![Line::toned(text, tone)])
}

pub struct Timers {
    file: PathBuf,
    list: Mutex<List>,
    engine: OnceLock<Weak<Engine>>,
    /// Wakes the thread: something was added, or the window opened.
    wake: OwnedFd,
}

impl Timers {
    pub fn new(file: PathBuf) -> Arc<Timers> {
        let wake = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).expect("an eventfd");
        Arc::new(Timers { file, list: Mutex::default(), engine: OnceLock::new(), wake })
    }

    pub fn start(self: &Arc<Self>, engine: Weak<Engine>) {
        if self.engine.set(engine).is_ok() {
            // Before the thread, which may get its turn later than the first new timer.
            let again = self.load();
            let me = self.clone();
            std::thread::Builder::new().name("timers".into()).spawn(move || me.work(again)).expect("a thread");
        }
    }

    pub fn wake(&self) {
        let _ = rustix::io::write(&self.wake, &1u64.to_ne_bytes());
    }

    // ---------- the file ----------

    /// Returns those that go on in the log.
    fn load(&self) -> Vec<Saved> {
        let Ok(text) = std::fs::read(&self.file) else { return vec![] };
        let saved: Vec<Saved> = match serde_json::from_slice(&text) {
            Ok(saved) => saved,
            Err(e) => {
                let aside = self.file.with_extension("broken");
                let _ = std::fs::rename(&self.file, &aside);
                complain(format!(
                    "The list of timers can't be read, so it is empty now. The old one is in {}, with a mistake at line {}, column {}",
                    aside.display(),
                    e.line(),
                    e.column()
                ));
                return vec![];
            }
        };
        let clock = Clock::now();
        let mut list = self.list.lock().unwrap();
        for s in saved.into_iter().take(MOST) {
            list.add(s, clock);
        }
        // Overdue ones are for the loop.
        let goes_on = |p: &&Pending| p.saved.what == What::Stopwatch || (p.saved.what == What::Timer && p.left(clock) > 0);
        list.pending.iter().filter(goes_on).map(|p| p.saved.clone()).collect()
    }

    fn save(&self, list: &List) {
        let all: Vec<&Saved> = list.pending.iter().map(|p| &p.saved).collect();
        let write = || {
            self.file.parent().map(std::fs::create_dir_all).transpose()?;
            let new = self.file.with_extension("new");
            std::fs::write(&new, serde_json::to_vec(&all)?)?;
            std::fs::rename(new, &self.file)
        };
        if let Err(e) = write() {
            complain(format!("The timers couldn't be saved, a restart would lose them: {}: {e}", self.file.display()));
        }
    }

    // ---------- the thread ----------

    /// `again`: from before the restart.
    fn work(self: Arc<Self>, again: Vec<Saved>) {
        let timer = |clock| timerfd_create(clock, TimerfdFlags::CLOEXEC).expect("a timer");
        let (steady, wall) = (timer(TimerfdClockId::Boottime), timer(TimerfdClockId::Realtime));
        let set = |fd: &OwnedFd, flags, ms: i64| {
            let ms = ms.max(1);
            let value = Timespec { tv_sec: ms / 1000, tv_nsec: ms % 1000 * 1_000_000 };
            let _ = timerfd_settime(fd, flags, &Itimerspec { it_interval: Timespec { tv_sec: 0, tv_nsec: 0 }, it_value: value });
        };
        for saved in again {
            let (me, Some(engine)) = (self.clone(), self.engine()) else { return };
            let count = move || {
                let out = saved.entry(&engine);
                let engine = Arc::downgrade(&engine);
                me.watch(saved.id, &out);
                if let Some(engine) = engine.upgrade() {
                    engine.finish(&out, Ok(()));
                }
            };
            // Without room for another thread it still rings, only nobody sees it count.
            if let Err(e) = std::thread::Builder::new().spawn(count) {
                complain(format!("There is no room for another thread, so a timer isn't in the log. The command “timer” lists it: {e}"));
            }
        }
        loop {
            let Some(engine) = self.engine() else { return };
            let clock = Clock::now();
            let mut list = self.list.lock().unwrap();
            let (fired, changed) = list.due(clock);
            if changed {
                self.save(&list);
            }
            let visible = engine.visible();
            let mut next = i64::MAX;
            for p in &list.pending {
                let left = p.left(clock);
                if p.saved.what == What::Timer {
                    next = next.min(left);
                }
                if visible && let Some(live) = &p.live {
                    live.out.set(live.block, Block::Big(p.count(clock)));
                    // Until the digits change.
                    next = next.min(if left > 0 { (left - 1) % 1000 + 1 } else { 1000 - -left % 1000 });
                }
            }
            let reminder = list.pending.iter().filter(|p| p.saved.what == What::Reminder).map(|p| p.saved.due).min();
            let empty = list.pending.is_empty();
            drop(list);
            fired.into_iter().for_each(|p| self.fire(p, clock, &engine));
            drop(engine);

            let mut fds = vec![PollFd::new(&self.wake, PollFlags::IN)];
            if next != i64::MAX {
                set(&steady, TimerfdTimerFlags::ABSTIME, clock.steady + next);
                fds.push(PollFd::new(&steady, PollFlags::IN));
            }
            if !empty {
                // Also ready when somebody sets the clock, however far away the time is.
                set(&wall, TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET, reminder.unwrap_or(clock.wall + (1 << 40)));
                fds.push(PollFd::new(&wall, PollFlags::IN));
            }
            let _ = poll(&mut fds, None);
            let _ = rustix::io::read(&self.wake, &mut [0; 8]);
        }
    }

    fn engine(&self) -> Option<Arc<Engine>> {
        self.engine.get()?.upgrade()
    }

    fn fire(&self, p: Pending, clock: Clock, engine: &Engine) {
        let title = capital(&p.title());
        let late = -p.left(clock);
        let late = if late > LATE { format!(", {} ago", short_length(late / 1000)) } else { String::new() };
        let (news, details) = match p.saved.what {
            What::Reminder => (title.clone(), format!("Reminder for {}{late}", at(p.saved.due, clock))),
            _ => (
                format!("{title}: time is up"),
                format!("{} from {}, over at {}{late}", p.length(), at(p.saved.start, clock), at(p.saved.due, clock)),
            ),
        };
        if let Some(live) = &p.live {
            live.out.set(live.block, plain(&news, Tone::Good));
            live.out.set(live.block + 1, plain(&details, Tone::Dim));
        } else {
            let out = p.saved.entry(engine);
            out.block(plain(&news, Tone::Good));
            out.dim(&details);
            engine.finish(&out, Ok(()));
        }
        let text = if p.saved.what == What::Reminder { details } else { format!("Time is up: {details}") };
        engine.send(Event::Notify { title, text });
    }

    // ---------- commands ----------

    /// Whether the command lists or stops, and one of them is private: then the answer has names in it, and maybe the line too.
    pub fn private(&self, command: &str, rest: &str) -> bool {
        let first = rest.split_whitespace().next().unwrap_or_default().to_lowercase();
        let names = match first.as_str() {
            "" => command != "stopwatch",
            first => ["list", "stop", "cancel", "remove", "delete"].contains(&first),
        };
        names && self.list.lock().unwrap().pending.iter().any(|p| p.saved.private)
    }

    pub fn run(self: &Arc<Self>, command: &str, rest: &str, line: &str, out: &Output) -> Result<(), String> {
        let rest = rest.trim();
        let (first, others) = rest.split_once(' ').unwrap_or((rest, ""));
        match first.to_lowercase().as_str() {
            "" | "list" if command != "stopwatch" || first == "list" => {
                self.show(out);
                return Ok(());
            }
            "stop" | "cancel" | "remove" | "delete" => return self.stop_named(others.trim(), out),
            _ => {}
        }
        let clock = Clock::now();
        let now = Timestamp::from_millisecond(clock.wall).map_err(|e| e.to_string())?.to_zoned_datetime(TimeZone::system());
        let (what, due, name) = match command {
            "timer" => {
                let (length, name) = timer(rest).ok_or("Write how long, for example: timer 10m tea")?;
                (What::Timer, clock.wall + length * 1000, name)
            }
            "remind" => {
                let (due, name) = reminder(rest, &now)
                    .ok_or("Write when and what, for example: remind 15:30 call, or: remind tomorrow 9:00 water the plants")?;
                if name.is_empty() {
                    return Err("Also write what to remind you of, for example: remind 15:30 call".into());
                }
                let due = due.timestamp().as_millisecond();
                if due <= clock.wall {
                    return Err(format!("{} has already passed", capital(&at(due, clock))));
                }
                (What::Reminder, due, name)
            }
            _ => (What::Stopwatch, clock.wall, rest.into()),
        };
        let name: String = clean(name.trim_matches('"')).chars().take(LONGEST_NAME).collect();
        let id = {
            let mut list = self.list.lock().unwrap();
            if list.pending.len() >= MOST {
                return Err(format!("There are already {MOST} timers and reminders. Stop some first, “timer” lists them"));
            }
            let id = list
                .add(Saved { id: 0, what, name: name.clone(), line: line.into(), start: clock.wall, due, private: out.private() }, clock);
            self.save(&list);
            id
        };
        if what == What::Reminder {
            self.wake();
            out.text(&capital(&name));
            out.dim(&format!("At {}, in {}", at(due, clock), short_length((due - clock.wall) / 1000)));
            return Ok(());
        }
        self.watch(id, out);
        Ok(())
    }

    /// Show it in the log until it is over or stopped.
    fn watch(self: &Arc<Self>, id: u64, out: &Output) {
        let (done, wait) = channel();
        {
            let mut list = self.list.lock().unwrap();
            let clock = Clock::now();
            let Some(p) = list.pending.iter_mut().find(|p| p.saved.id == id) else {
                return out.forget(); // It rang or was stopped just now.
            };
            let block = out.block(Block::Big(p.count(clock)));
            let name = if p.saved.name.is_empty() { String::new() } else { format!("{}, ", capital(&p.saved.name)) };
            out.dim(&if p.saved.what == What::Stopwatch {
                format!("{name}since {}", at(p.saved.start, clock))
            } else {
                format!("{name}until {}", at(p.saved.due, clock))
            });
            p.live = Some(Live { out: out.clone(), block, _done: done });
        }
        self.wake();
        let me = Arc::downgrade(self);
        out.on_stop(move || {
            if let Some(me) = me.upgrade() {
                me.stopped(id);
            }
        });
        let _ = wait.recv(); // An error, because the other end is dropped when it's over.
    }

    /// The user stopped its entry, or the launcher is quitting.
    fn stopped(&self, id: u64) {
        let mut list = self.list.lock().unwrap();
        let Some(i) = list.pending.iter().position(|p| p.saved.id == id) else { return };
        if self.engine().is_none_or(|e| e.ending()) {
            list.pending[i].live = None; // It stays in the file, and goes on after the restart.
            return;
        }
        let p = list.pending.remove(i);
        self.save(&list);
        end(&p);
    }

    fn stop_named(&self, name: &str, out: &Output) -> Result<(), String> {
        let mut list = self.list.lock().unwrap();
        let wanted = name.to_lowercase();
        let hits: Vec<usize> = match wanted.as_str() {
            "all" => (0..list.pending.len()).collect(),
            "" if list.pending.len() == 1 => vec![0],
            "" if list.pending.is_empty() => vec![],
            "" => return Err("There are several. Write which one, or: timer stop all".into()),
            _ => (0..list.pending.len()).filter(|i| list.pending[*i].title().to_lowercase() == wanted).collect(),
        };
        if hits.is_empty() {
            return Err(if name.is_empty() || wanted == "all" {
                "Nothing to stop: no timer is running".into()
            } else {
                format!("No timer or reminder is called “{name}”. “timer” lists them")
            });
        }
        let stopped: Vec<Pending> = hits.into_iter().rev().map(|i| list.pending.remove(i)).collect();
        self.save(&list);
        drop(list);
        self.wake();
        let names: Vec<String> = stopped.iter().rev().map(|p| capital(&p.title())).collect();
        stopped.iter().for_each(end);
        out.text(&format!("Stopped: {}", names.join(", ")));
        Ok(())
    }

    fn show(&self, out: &Output) {
        let (list, clock) = (self.list.lock().unwrap(), Clock::now());
        let mut all: Vec<&Pending> = list.pending.iter().collect();
        all.sort_by_key(|p| p.saved.due);
        if all.is_empty() {
            out.text("No timers and no reminders");
            return;
        }
        let item = |p: &&Pending| {
            let title = p.title();
            // The row is still there when nothing private is left.
            let stop = format!("{}timer stop {title}", if p.saved.private { " " } else { "" });
            Item {
                id: format!("timer:{}", p.saved.id),
                subtitle: match p.saved.what {
                    What::Timer => format!("{} left, until {}", p.count(clock), at(p.saved.due, clock)),
                    What::Reminder => format!("At {}, in {}", at(p.saved.due, clock), short_length(p.left(clock) / 1000)),
                    What::Stopwatch => format!("{} since {}", p.count(clock), at(p.saved.start, clock)),
                },
                action: Action::Fill(stop.clone()),
                more: vec![("Stop".into(), Action::Run(stop))],
                title: capital(&title),
                icon: Icon::Builtin("command".into()),
                kind: Kind::Command,
                matched: vec![],
                score: 0,
                choice: Default::default(),
                provider: String::new(),
            }
        };
        out.block(Block::List(all.iter().map(item).collect()));
    }
}

/// Its entry in the log says how far it got.
fn end(p: &Pending) {
    let clock = Clock::now();
    if let Some(live) = &p.live {
        match p.saved.what {
            What::Stopwatch => live.out.set(live.block, Block::Big(p.count(clock))),
            _ => live.out.set(live.block, plain(&format!("Stopped with {} left", p.count(clock)), Tone::Normal)),
        }
    }
}

/// "10m tea", "tea 10m", "5" minutes, "1:30" minutes and seconds. In seconds, with the name.
fn timer(text: &str) -> Option<(i64, String)> {
    let words: Vec<&str> = text.split_whitespace().filter(|w| !w.eq_ignore_ascii_case("for")).collect();
    let length = |words: &[&str]| {
        let text = words.join(" ").to_lowercase();
        let parts: Vec<Option<i64>> = text.split(':').map(|p| p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse().ok())?).collect();
        let seconds = match parts[..] {
            [Some(m)] => m.checked_mul(60)?,
            [Some(m), Some(s @ 0..60)] if m < 10_000 => m * 60 + s,
            [Some(h), Some(m @ 0..60), Some(s @ 0..60)] if h < 10_000 => h * 3600 + m * 60 + s,
            _ => {
                let l = Length::parse(&text).filter(|l| l.months == 0)?;
                l.days.checked_mul(86400)?.checked_add(l.seconds)?
            }
        };
        (1..=366 * 86400).contains(&seconds).then_some(seconds)
    };
    // "5 tea" is five minutes, but "2 years" isn't two.
    if let [number, unit, ..] = words[..]
        && number.bytes().all(|b| b.is_ascii_digit())
        && Length::parse(&format!("1 {}", unit.to_lowercase())).is_some_and(|l| l.months > 0)
    {
        return None;
    }
    // As many words as possible from the start, or else from the end.
    let from_start = (1..=words.len().min(8)).rev().find_map(|n| Some((length(&words[..n])?, words[n..].join(" "))));
    from_start.or_else(|| (1..words.len()).find_map(|n| Some((length(&words[n..])?, words[..n].join(" ")))))
}

/// "15:30 call", "tomorrow 9:00 call", "in 2 hours call", "me to call at 15:30".
fn reminder(text: &str, now: &ZonedDateTime) -> Option<(ZonedDateTime, String)> {
    let is = |w: Option<&&str>, any: &[&str]| w.is_some_and(|w| any.iter().any(|a| w.eq_ignore_ascii_case(a)));
    let mut words: Vec<&str> = text.split_whitespace().collect();
    if is(words.first(), &["me"]) {
        words.remove(0);
    }
    let when = |words: &[&str]| dates::moment(&words.join(" ").to_lowercase(), now);
    let name = |mut words: &[&str]| {
        while is(words.first(), &["to", "that", "about"]) {
            words = &words[1..];
        }
        while is(words.last(), &["at", "on"]) {
            words = &words[..words.len() - 1];
        }
        words.join(" ")
    };
    let from_start = (1..=words.len().min(8)).rev().find_map(|n| Some((when(&words[..n])?, name(&words[n..]))));
    from_start.or_else(|| (1..words.len()).find_map(|n| Some((when(&words[n..])?, name(&words[..n])))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::{Activation, Database, Entry, State, store::Memory};
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    use std::process::Command;
    use std::time::{Duration, Instant};

    fn saved(what: What, start: i64, due: i64) -> Saved {
        Saved { id: 0, what, name: "tea".into(), line: "x".into(), start, due, private: false }
    }

    #[test]
    #[rustfmt::skip]
    fn what_was_typed() {
        for (text, want) in [
            ("10m tea", Some((600, "tea"))), ("1 h 30 min big roast", Some((5400, "big roast"))), ("tea 10m", Some((600, "tea"))), ("5", Some((300, ""))), ("5 tea", Some((300, "tea"))),
            ("1:30 Eggs", Some((90, "Eggs"))), ("1:00:05", Some((3605, ""))), ("for 10 minutes", Some((600, ""))), ("1.5h", Some((5400, ""))), ("2 days", Some((172800, ""))),
            ("90s 4 cups", Some((90, "4 cups"))), ("tea", None), ("0", None), ("", None), ("99999999999999999999", None), ("1:99", None), ("-5m", None), ("2 years", None),
        ] {
            assert_eq!(timer(text), want.map(|(s, n)| (s, n.to_string())), "{text}");
        }
        for (text, want) in [
            ("23:30 call Mum", Some(("2026-12-24 23:30", "call Mum"))), ("15:30 call", Some(("2026-12-25 15:30", "call"))), ("tomorrow 9:00 water", Some(("2026-12-25 09:00", "water"))),
            ("me to call at 23:30", Some(("2026-12-24 23:30", "call"))), ("me tomorrow to call", Some(("2026-12-25 09:00", "call"))), ("in 2 hours sleep", Some(("2026-12-25 00:15", "sleep"))),
            ("10m look", Some(("2026-12-24 22:25", "look"))), ("next friday 6 pm party", Some(("2027-01-01 18:00", "party"))), ("24 dec 2027 gifts", Some(("2027-12-24 09:00", "gifts"))),
            ("23:30", Some(("2026-12-24 23:30", ""))), ("call mum", None), ("", None), ("25:00 call", None),
        ] {
            let found = reminder(text, &dates::test_now()).map(|(t, n)| (t.strftime("%Y-%m-%d %H:%M").to_string(), n));
            assert_eq!(found, want.map(|(t, n)| (t.to_string(), n.to_string())), "{text}");
        }
        assert_eq!([5, 65, 3725].map(digits), ["0:05", "1:05", "1:02:05"]);
    }

    #[test]
    fn random_lines() {
        const PIECES: &[&str] = &[
            "5", "10", ":", " ", " ", " ", "m", "h", "min", "month", "for", "in", "at", "to", "me", "tomorrow", "24 dec", "friday", "9:00",
            "99999999999", "-", ".", "é", "\"", "pm", "years",
        ];
        let (mut seed, now, mut found) = (5u64, dates::test_now(), 0);
        for _ in 0..20_000 {
            let mut next = |n: usize| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (seed >> 33) as usize % n
            };
            let line: String = (0..1 + next(10)).map(|_| PIECES[next(PIECES.len())]).collect();
            if let Some((seconds, _)) = timer(&line) {
                assert!((1..=366 * 86400).contains(&seconds), "{line}");
                found += 1;
            }
            found += reminder(&line, &now).is_some() as usize;
        }
        assert!(found > 1000, "{found}");
    }

    /// A timer of 10 minutes and a reminder in 10 minutes, and what happens to the clocks.
    #[test]
    fn clocks_that_jump() {
        const M: i64 = 60_000;
        let start = Clock { wall: 1_000 * M, steady: 5 * M };
        let list = || {
            let mut list = List::default();
            list.add(saved(What::Timer, start.wall, start.wall + 10 * M), start);
            list.add(saved(What::Reminder, start.wall, start.wall + 10 * M), start);
            list
        };
        let after = |list: &mut List, wall: i64, steady: i64| {
            list.due(Clock { wall: start.wall + wall * M, steady: start.steady + steady * M })
                .0
                .iter()
                .map(|p| p.saved.what)
                .collect::<Vec<_>>()
        };
        // An ordinary day, or asleep in between: once each, late or not.
        let mut l = list();
        assert_eq!(after(&mut l, 9, 9), []);
        assert_eq!(after(&mut l, 300, 300), [What::Timer, What::Reminder]);
        assert_eq!(after(&mut l, 301, 301), []);
        // Set an hour ahead: the reminder's time has come, the timer's not.
        let mut l = list();
        assert_eq!(after(&mut l, 61, 1), [What::Reminder]);
        assert_eq!(l.pending[0].saved.due, start.wall + 70 * M);
        assert_eq!(after(&mut l, 70, 10), [What::Timer]);
        // Set an hour back: the timer doesn't wait for it.
        let mut l = list();
        assert_eq!(after(&mut l, -50, 10), [What::Timer]);
        assert_eq!(after(&mut l, 9, 69), []);
        assert_eq!(after(&mut l, 10, 70), [What::Reminder]);
    }

    struct Test {
        engine: Arc<Engine>,
        events: async_channel::Receiver<Event>,
        timers: Arc<Timers>,
        file: PathBuf,
    }

    impl Test {
        fn new(file: PathBuf) -> Test {
            let (engine, events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
            let timers = Timers::new(file.clone());
            timers.start(Arc::downgrade(&engine));
            Test { engine, events, timers, file }
        }
        fn begin(&self, line: &str) -> std::thread::JoinHandle<Result<(), String>> {
            let (engine, timers, line) = (self.engine.clone(), self.timers.clone(), line.to_string());
            std::thread::spawn(move || {
                let out = engine.entry(&line, Source::User);
                let (command, rest) = line.split_once(' ').unwrap_or((&line, ""));
                let result = timers.run(command, rest, &line, &out);
                engine.finish(&out, result.clone());
                result
            })
        }
        fn run(&self, line: &str) -> Result<String, String> {
            self.begin(line).join().unwrap().map(|()| self.newest().text())
        }
        fn newest(&self) -> Entry {
            self.engine.log(None, 1).remove(0)
        }
        fn notes(&self) -> Vec<String> {
            std::iter::from_fn(|| self.events.try_recv().ok())
                .filter_map(|e| if let Event::Notify { title, .. } = e { Some(title) } else { None })
                .collect()
        }
        fn saved(&self) -> Vec<String> {
            let all: Vec<Saved> = serde_json::from_slice(&std::fs::read(&self.file).unwrap()).unwrap();
            all.into_iter().map(|s| s.name).collect()
        }
    }

    impl Drop for Test {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.file.parent().and_then(|p| p.parent()).unwrap());
        }
    }

    fn file(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("timers-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder.join("deeper/timers.json")
    }
    fn wait(until: impl Fn() -> bool) {
        let start = Instant::now();
        while !until() {
            assert!(start.elapsed() < Duration::from_secs(5), "waited too long");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn counts_and_rings_once() {
        let t = Test::new(file("ring"));
        t.engine.opened();
        let start = Instant::now();
        let running = t.begin("timer 2s tea");
        wait(|| !t.engine.running().is_empty() && t.file.exists());
        assert_eq!(t.saved(), ["tea"]);
        running.join().unwrap().unwrap();
        assert!((1950..2400).contains(&start.elapsed().as_millis()), "{:?}", start.elapsed());
        // The same entry says so, there is no second one.
        let log = t.engine.log(None, 10);
        assert_eq!((log.len(), &log[0].state, log[0].blocks.len()), (1, &State::Done, 2));
        assert!(log[0].text().starts_with("Tea: time is up\n2 s from "), "{}", log[0].text());
        // The window saw it count.
        let mut seen = vec![];
        let mut notes = 0;
        while let Ok(event) = t.events.try_recv() {
            match event {
                Event::Entry(e) => {
                    if let Some(Block::Big(b)) = e.blocks.first()
                        && seen.last() != Some(b)
                    {
                        seen.push(b.clone())
                    }
                }
                Event::Notify { title, .. } => {
                    assert_eq!(title, "Tea");
                    notes += 1
                }
                _ => {}
            }
        }
        assert_eq!((seen, notes), (vec!["0:02".into(), "0:01".into()], 1));
        assert!(t.saved().is_empty());

        // After another command on the same line, whose answer stays.
        let out = t.engine.entry("calc 6*7 && timer 1s", Source::User);
        out.big("42");
        t.timers.run("timer", "1s", "timer 1s", &out).unwrap();
        assert!(t.newest().text().starts_with("42\n1 s timer: time is up\n1 s from "), "{}", t.newest().text());
    }

    /// The thread gets its turn only after somebody has set a new timer. That one is not from before the restart.
    #[test]
    fn a_timer_before_the_thread() {
        let path = file("early");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let now = Clock::now().wall;
        std::fs::write(&path, serde_json::to_vec(&[saved(What::Timer, now, now + 3_600_000)]).unwrap()).unwrap();
        let (engine, events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        let timers = Timers::new(path.clone());
        // What `start` does, in slow motion.
        assert!(timers.engine.set(Arc::downgrade(&engine)).is_ok());
        let again = timers.load();
        let t = Test { engine, events, timers, file: path };
        let early = t.begin("timer 1h early");
        wait(|| t.timers.list.lock().unwrap().pending.iter().any(|p| p.live.is_some()));
        let me = t.timers.clone();
        std::thread::spawn(move || me.work(again));
        wait(|| t.timers.list.lock().unwrap().pending.iter().all(|p| p.live.is_some()));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!early.is_finished(), "its command ended, and the count stands still");
        let log = t.engine.log(None, 10);
        assert!(log.len() == 2 && log.iter().all(|e| e.state == State::Running), "{log:?}");
        t.timers.run("timer", "stop all", "timer stop all", &t.engine.entry("timer stop all", Source::User)).unwrap();
        early.join().unwrap().unwrap();
    }

    #[test]
    fn lists_and_stops() {
        let t = Test::new(file("list"));
        assert_eq!(t.run("timer").unwrap(), "No timers and no reminders");
        assert!(t.run("timer stop").unwrap_err().contains("Nothing to stop"));
        assert!(t.run("timer soon").unwrap_err().contains("timer 10m tea"));
        assert!(t.run("remind 15:30").unwrap_err().contains("what to remind"));
        assert!(t.run("remind 2020-01-01 x").unwrap_err().contains("already passed"));
        let (tea, watch) = (t.begin("timer 1h tea"), t.begin("stopwatch"));
        wait(|| t.timers.list.lock().unwrap().pending.iter().filter(|p| p.live.is_some()).count() == 2);
        assert!(t.run("remind in 3 days Water plants").unwrap().starts_with("Water plants\nAt "));
        let all = t.run("timer list").unwrap();
        assert_eq!(all, "Stopwatch\nTea\nWater plants");
        assert!(t.run("timer stop").unwrap_err().contains("several"));
        assert!(t.run("timer stop coffee").unwrap_err().contains("coffee"));
        assert_eq!(t.run("timer stop Tea").unwrap(), "Stopped: Tea");
        tea.join().unwrap().unwrap();
        // Stopping its entry stops it too.
        let id = t.engine.running()[0];
        t.engine.stop(id);
        watch.join().unwrap().unwrap();
        assert_eq!(t.saved(), ["Water plants"]);
        assert_eq!(t.run("timer stop all").unwrap(), "Stopped: Water plants");
        assert!(t.saved().is_empty() && t.notes().is_empty());
    }

    /// Reads everything in the state folder but the file of timers.
    #[test]
    fn private_ones_stay_out_of_the_log() {
        let path = file("private");
        let folder = path.parent().unwrap();
        std::fs::create_dir_all(folder).unwrap();
        let start = || {
            // The threads of the engine before this one need a moment to let go of the log.
            let since = Instant::now();
            let store = loop {
                let (store, problem) = Database::open(folder);
                let Some(why) = problem else { break store };
                assert!(since.elapsed() < Duration::from_secs(5), "{why}");
                std::thread::sleep(Duration::from_millis(10));
            };
            let tools = crate::Tools::new(path.clone(), crate::Shell::new("/bin/sh".into(), folder.into()));
            Engine::new(Default::default(), Arc::new(store), vec![Arc::new(tools)])
        };
        let found = || {
            let files = std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()).filter(|f| *f != path);
            let files: Vec<Vec<u8>> = files.map(|f| std::fs::read(f).unwrap().to_ascii_lowercase()).collect();
            ["plugh", "xyzzy"].map(|word| files.iter().any(|f| f.windows(word.len()).any(|w| w == word.as_bytes())))
        };
        let read = || serde_json::from_slice::<Vec<serde_json::Value>>(&std::fs::read(&path).unwrap_or_default()).unwrap_or_default();
        type Events = async_channel::Receiver<Event>;
        let rings = |events: &Events| while !matches!(events.recv_blocking().unwrap(), Event::Notify { .. }) {};
        let done = |events: &Events, line: &str| loop {
            if let Event::Entry(e) = events.recv_blocking().unwrap()
                && e.input == line
                && e.state != State::Running
            {
                break e;
            }
        };

        let (engine, events) = start();
        engine.submit(" timer 1s xyzzy").unwrap();
        rings(&events);
        for line in [" timer 1h xyzzy one", " remind tomorrow 9:00 xyzzy two", " stopwatch xyzzy three", "timer 1h plugh"] {
            engine.submit(line).unwrap();
        }
        wait(|| read().len() == 4);
        for line in ["timer", "timer stop xyzzy", "timer stop xyzzy two"] {
            engine.submit(line).unwrap();
            done(&events, line);
        }
        engine.end();
        assert_eq!(found(), [true, false]);
        drop(engine);

        // The time of one is over before the restart. Another one is written as older versions did it.
        let mut all = read();
        assert_eq!(all.len(), 3);
        for one in &mut all {
            match one["name"].as_str().unwrap() {
                "xyzzy one" => one["due"] = one["start"].clone(),
                "plugh" => assert_eq!(one.as_object_mut().unwrap().remove("private"), Some(false.into())),
                _ => {}
            }
        }
        std::fs::write(&path, serde_json::to_vec(&all).unwrap()).unwrap();
        let (engine, events) = start();
        rings(&events);
        engine.submit("timer").unwrap();
        let list = done(&events, "timer");
        let Some(Block::List(rows)) = list.blocks.first() else { panic!("{list:?}") };
        assert_eq!(rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Xyzzy three", "Plugh"]);
        engine.submit("timer stop all").unwrap();
        done(&events, "timer stop all");
        engine.activate(&rows[0], 1, Activation::default());
        done(&events, "timer stop xyzzy three");
        engine.end();
        assert_eq!(found(), [true, false]);
        let _ = std::fs::remove_dir_all(folder.parent().unwrap());
    }

    /// Runs itself again as a process of its own, because it changes a limit.
    #[test]
    fn a_restart_without_room_for_threads() {
        if std::env::var_os("ALONE").is_none() {
            let (mut me, name) = (Command::new(std::env::current_exe().unwrap()), "timers::tests::a_restart_without_room_for_threads");
            let out = me.args([name, "--exact", "--nocapture"]).env("ALONE", "1").output().unwrap();
            let said = [out.stdout, out.stderr].map(|s| String::from_utf8_lossy(&s).into_owned()).concat();
            assert!(out.status.success() && said.contains("1 passed"), "{said}");
            return;
        }
        let path = file("shortage");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let now = Clock::now().wall;
        let mut all = vec![saved(What::Timer, now, now + 1500), saved(What::Timer, now, now + 3_600_000)];
        all[1].name = "roast".into();
        std::fs::write(&path, serde_json::to_vec(&all).unwrap()).unwrap();
        let (engine, events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        let timers = Timers::new(path.clone());
        // What `start` does, only that there is no room any more when its thread gets its turn.
        assert!(timers.engine.set(Arc::downgrade(&engine)).is_ok());
        let (again, me, (go, start)) = (timers.load(), timers.clone(), channel());
        std::thread::spawn(move || {
            start.recv().unwrap();
            me.work(again);
        });
        let t = Test { engine, events, timers, file: path };
        let before = getrlimit(Resource::Nproc);
        setrlimit(Resource::Nproc, Rlimit { current: Some(1), ..before }).unwrap();
        assert!(std::thread::Builder::new().spawn(|| ()).is_err(), "the test itself doesn't work here");
        go.send(()).unwrap();
        wait(|| t.notes() == ["Tea"]);
        setrlimit(Resource::Nproc, before).unwrap();
        assert!(t.newest().text().starts_with("Tea: time is up"), "{}", t.newest().text());
        assert_eq!(t.saved(), ["roast"]);
        assert_eq!(t.run("timer stop roast").unwrap(), "Stopped: Roast");
    }

    #[test]
    fn survives_a_restart() {
        let path = file("restart");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let now = Clock::now().wall;
        let mut all = vec![
            saved(What::Timer, now - 7_200_000, now - 3_600_000),
            saved(What::Reminder, now, now + 700),
            saved(What::Timer, now, now + 3_600_000),
        ];
        all[1].name = "call".into();
        std::fs::write(&path, serde_json::to_vec(&all).unwrap()).unwrap();
        let t = Test::new(path.clone());
        wait(|| t.saved().len() == 1);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(t.notes(), ["Tea", "Call"]);
        let log = t.engine.log(None, 10);
        assert!(log.iter().any(|e| e.text().contains("time is up") && e.text().ends_with(", 1 h ago")), "{log:?}");
        assert!(log.iter().any(|e| e.state == State::Running && e.source == Source::Timer));

        // Quitting is not stopping.
        t.engine.end();
        wait(|| t.engine.running().is_empty());
        assert_eq!(t.saved().len(), 1);

        std::fs::write(&path, "{ not json").unwrap();
        let t = Test::new(path.clone());
        assert_eq!(t.run("timer").unwrap(), "No timers and no reminders");
        assert_eq!(std::fs::read(path.with_extension("broken")).unwrap(), b"{ not json");
    }
}
