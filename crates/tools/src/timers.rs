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
    fn take_due(&mut self, clock: Clock) -> (Vec<Pending>, bool) {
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
            let (fired, changed) = list.take_due(clock);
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
        engine.send(Event::Notify { title, text, buttons: vec![] });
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
mod tests;
