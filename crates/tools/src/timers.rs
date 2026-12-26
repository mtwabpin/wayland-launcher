//! "timer 10m tea", "remind 15:30 call", "alarm 7:00", "stopwatch". They survive a restart of the launcher or the computer.
//!
//! A reminder is for a time on the clock. A timer is for a length of time: when the clock is set, it still takes as long as it was asked to.
use crate::dates::Length;
use commands::{No, about, again, is_reminder, ringing};
use file::Files;
use launcher_core::saved::undo::{self, Keep};
use launcher_core::{Action, Block, Call, Due, DueKind, Engine, Event, Found, Line, Output, Source, Tone, complain, saved};
use list::{Clock, List, Live, News, Pending, RINGS, Saved, Step, What, tidy, zoned};
use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use rustix::time::{Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create, timerfd_settime};
use serde_json::{Value, json};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use text::{at, capital, late, several};

mod commands;
mod file;
mod list;
mod repeat;
mod text;
mod when;

pub use commands::{by_number, preview};

/// Of one reminder that repeats, for the agenda.
const MOST_DATES: usize = 500;

fn plain(text: &str, tone: Tone) -> Block {
    Block::Text(vec![Line::toned(text, tone)])
}

/// An entry about it that didn't start from its line.
fn entry(s: &Saved, engine: &Engine) -> Output {
    if s.private { engine.private_entry(&s.line, Source::Timer) } else { engine.entry(&s.line, Source::Timer) }
}

pub struct Timers {
    files: Files,
    list: Mutex<List>,
    /// Whether one of them is private. The window asks while the list may be busy with the disk.
    secret: AtomicBool,
    engine: OnceLock<Weak<Engine>>,
    /// Wakes the thread: something was added, or the window opened.
    wake: OwnedFd,
}

impl Timers {
    pub fn new(file: PathBuf) -> Arc<Timers> {
        let wake = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).expect("an eventfd");
        let (files, list, secret) = (Files::new(file), Mutex::default(), AtomicBool::new(false));
        Arc::new(Timers { files, list, secret, engine: OnceLock::new(), wake })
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

    /// Returns those that go on in the log.
    fn load(&self) -> Vec<Saved> {
        let clock = Clock::now();
        let mut list = self.list.lock().unwrap();
        *list = self.files.load(clock);
        self.secret.store(list.any_private(), Ordering::Relaxed);
        // Overdue ones are for the loop.
        let goes_on = |p: &&Pending| p.saved.what == What::Stopwatch || (p.saved.what == What::Timer && p.left(clock) > 0);
        list.pending.iter().filter(goes_on).map(|p| p.saved.clone()).collect()
    }

    fn save(&self, list: &List) {
        self.secret.store(list.any_private(), Ordering::Relaxed);
        self.files.save(list);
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
                let out = entry(&saved, &engine);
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
            let (news, changed) = list.take_due(clock);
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
            let (reminder, empty) = (list.next(), list.pending.is_empty());
            drop(list);
            for one in news {
                match one {
                    News::Timer(p) => self.fire(p, clock, &engine),
                    News::Reminder { saved, missed } => remind(&saved, missed, clock, &engine),
                    News::Ring { saved, again } => self.ring(&saved, again, clock, &engine),
                    News::Quiet { saved, ring } => {
                        ring.iter().for_each(|out| hush(&saved, out, "Nobody has stopped it, so it is quiet now", &engine));
                    }
                }
            }
            drop(engine);

            let mut fds = vec![PollFd::new(&self.wake, PollFlags::IN)];
            if next != i64::MAX {
                set(&steady, TimerfdTimerFlags::ABSTIME, clock.steady + next);
                fds.push(PollFd::new(&steady, PollFlags::IN));
            }
            if !empty {
                // Also ready when somebody sets the clock, however far away the time is.
                set(
                    &wall,
                    TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET,
                    reminder.unwrap_or(i64::MAX).min(clock.wall + (1 << 40)),
                );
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
        let (s, title) = (&p.saved, capital(&p.saved.title()));
        let news = format!("{title}: time is up");
        let details = format!("{} from {}, over at {}{}", s.length(), at(s.start, clock), at(s.due, clock), late(s.due, clock));
        if let Some(live) = &p.live {
            live.out.set(live.block, plain(&news, Tone::Good));
            live.out.set(live.block + 1, plain(&details, Tone::Dim));
        } else {
            let out = entry(s, engine);
            out.block(plain(&news, Tone::Good));
            out.dim(&details);
            engine.finish(&out, Ok(()));
        }
        engine.send(Event::Notify { title, text: format!("Time is up: {details}"), buttons: vec![] });
    }

    /// It rings, for the first time or again. Its entry goes on until somebody stops it: with Ctrl+C, with its button, or with "alarm stop".
    fn ring(self: &Arc<Self>, s: &Saved, again: bool, clock: Clock, engine: &Engine) {
        let (title, text) = (capital(&s.title()), text::went_off(s, None, clock));
        if !again {
            let out = entry(s, engine);
            out.block(plain(&title, Tone::Good));
            out.dim(&format!("{text}. It rings each minute until {}, or until you stop it", at(s.due + RINGS, clock)));
            out.block(ringing(s));
            let mut list = self.list.lock().unwrap();
            match list.pending.iter_mut().find(|p| p.saved.id == s.id && p.saved.rings.is_some()) {
                Some(p) => p.ring = Some(out.clone()),
                None => return engine.finish(&out, Ok(())), // Somebody was very quick.
            }
            drop(list);
            let (me, id) = (Arc::downgrade(self), s.id);
            out.on_stop(move || {
                if let Some(me) = me.upgrade() {
                    me.silence(id);
                }
            });
        }
        engine.send(Event::Notify { title, text, buttons: buttons(s, "Stop") });
    }

    /// The user stopped the entry of an alarm, or the launcher is quitting.
    fn silence(&self, id: u64) {
        let mut list = self.list.lock().unwrap();
        let Some(engine) = self.engine() else { return };
        if engine.ending() {
            // It stays in the file, and rings again after the restart.
            let ring = list.pending.iter_mut().find(|p| p.saved.id == id).and_then(|p| p.ring.take());
            drop(list);
            return ring.iter().for_each(|out| engine.finish(out, Ok(())));
        }
        if let Some(step) = commands::done(&list, id) {
            let _ = self.commit(list, step, Clock::now()); // Only what adds one can fail.
        }
    }

    /// What is taken out of the list says so in its entry.
    fn end(&self, p: &Pending) {
        let clock = Clock::now();
        if let Some(live) = &p.live {
            match p.saved.what {
                What::Stopwatch => live.out.set(live.block, Block::Big(p.count(clock))),
                _ => live.out.set(live.block, plain(&format!("Stopped with {} left", p.count(clock)), Tone::Normal)),
            }
        }
        if let Some((out, engine)) = p.ring.as_ref().zip(self.engine()) {
            hush(&p.saved, out, &format!("Stopped at {}", at(clock.wall, clock)), &engine);
        }
    }

    // ---------- commands ----------

    /// Whether the answer has names in it, and maybe the line too, and one of them is private.
    pub fn private(&self, command: &str, rest: &str) -> bool {
        commands::verb(command, rest).is_some() && self.secret.load(Ordering::Relaxed)
    }

    pub fn run(self: &Arc<Self>, call: &Call, out: &Output) -> Result<(), String> {
        let (command, rest) = (call.name.as_str(), call.rest.trim());
        if [rest, &call.line].into_iter().any(launcher_core::secrets::names_key) {
            return Err(
                "there is a key or a password in this line, and timers and reminders are kept in a file. So nothing was saved".into()
            );
        }
        if let Some(verb) = commands::verb(command, rest) {
            match self.act(verb, call, out) {
                Err(No::Miss(_)) if commands::is_whole(command, rest) => {} // "cancel the gym at 6pm"
                Err(No::Miss(why) | No::Wrong(why)) => return Err(why),
                Ok(()) => return Ok(()),
            }
        }
        if is_reminder(command) {
            return self.remind(call, out);
        }
        let clock = Clock::now();
        let (what, due, name) = match command {
            "timer" => {
                let (length, name) = timer(rest).ok_or("Write how long, for example: timer 10m tea")?;
                (What::Timer, clock.wall + length * 1000, name)
            }
            _ => (What::Stopwatch, clock.wall, rest.into()),
        };
        let name = tidy(name.trim_matches('"'));
        let saved = Saved { name, line: call.line.clone(), private: out.private(), ..commands::new(what, due, clock) };
        let id = {
            let mut list = self.list.lock().unwrap();
            list.room(std::slice::from_ref(&saved), &[])?;
            let id = list.add(saved, clock);
            self.save(&list);
            id
        };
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
        drop(list);
        self.end(&p);
    }

    // ---------- for others ----------

    pub fn due(&self, from: i64, to: i64) -> Vec<Due> {
        let list = self.list.lock().unwrap();
        let mut all = vec![];
        for s in list.pending.iter().map(|p| &p.saved).filter(|s| s.what.is_reminder() && !s.private) {
            let first = match &s.repeat {
                Some(rule) if from > s.due => rule.after(from - 1),
                _ => s.due,
            };
            let next = |t: &i64| s.repeat.as_ref().map(|rule| rule.after(*t));
            for time in std::iter::successors(Some(first), next).take(MOST_DATES).take_while(|t| *t < to).filter(|t| *t >= from) {
                all.push(Due {
                    id: if s.repeat.is_some() { format!("{}:{time}", s.id) } else { s.id.to_string() },
                    title: capital(&s.title()),
                    kind: DueKind::Reminder,
                    from: time,
                    to: None,
                    whole_day: false,
                    note: s.repeat.as_ref().map(|rule| rule.to_string()).unwrap_or_default(),
                    source: if s.what == What::Alarm { "alarm" } else { "reminders" }.into(),
                    provider: String::new(),
                    action: Some(Action::Fill(commands::change(s))),
                });
            }
        }
        all
    }

    /// For the backup: into this folder.
    pub fn back_up(&self, folder: &Path) -> Result<Option<String>, String> {
        file::back_up(&self.list.lock().unwrap(), folder)
    }

    /// What of a backup isn't here: a piece with those that come, and one with those that went off. The page shows the first ones.
    pub fn look(&self, folder: &Path) -> Result<Vec<Found>, String> {
        let list = self.list.lock().unwrap();
        let (coming, past) = file::find(&list, folder, Clock::now().wall)?;
        let have = list.pending.iter().filter(|p| p.saved.what.is_reminder()).count();
        let piece = |id: &str, title: String, have, all: &mut dyn Iterator<Item = &Saved>| {
            let one = |s: &Saved| match &s.repeat {
                Some(rule) => format!("{}, {rule}", s.title()),
                None => format!("{}, {}", s.title(), zoned(s.due).strftime("%-d %B %Y %H:%M")),
            };
            let (text, more) = saved::listing(all.map(one).collect(), 5, "\n", file::IN_BACKUP);
            let text = if have > 0 { format!("Beside the {have} that are here:\n{text}") } else { text };
            Found { id: id.into(), title, text, more, ..Found::default() }
        };
        let mut all = vec![];
        if !coming.is_empty() {
            all.push(piece("coming", several(coming.len(), "reminder"), have, &mut coming.iter()));
        }
        if !past.is_empty() {
            all.push(piece("past", several(past.len(), "past reminder"), list.past.len(), &mut past.iter().map(|p| &p.saved)));
        }
        if all.is_empty() { Err(saved::SAME.into()) } else { Ok(all) }
    }

    pub fn restore(&self, folder: &Path, wanted: &dyn Fn(&str) -> bool, keep: &Keep) -> Result<Option<String>, String> {
        let (list, clock) = (self.list.lock().unwrap(), Clock::now());
        let (mut put, mut put_past) = file::find(&list, folder, clock.wall)?;
        if !wanted("coming") {
            put.clear();
        }
        if !wanted("past") {
            put_past.clear();
        }
        let (coming, past) = (put.len(), put_past.len());
        list.room(&put, &[])?;
        // The numbers that they will have, so that the way back can name them.
        let all = put.iter_mut().chain(put_past.iter_mut().map(|p| &mut p.saved));
        all.zip(list.last_id + 1..).for_each(|(s, id)| s.id = id);
        keep.json(file::CHANGED, &file::Changed { came: put.clone(), came_past: put_past.clone(), ..file::Changed::default() })?;
        self.commit_whole(list, Step { put, put_past, ..Step::default() }, clock, keep)?;
        let parts = [(coming, "reminder"), (past, "past reminder")];
        let parts: Vec<String> = parts.into_iter().filter(|(n, _)| *n > 0).map(|(n, what)| several(n, what)).collect();
        Ok((!parts.is_empty()).then(|| format!("{} came back", parts.join(" and "))))
    }

    /// The way back from `restore`, or from this: those that came go, unless the user has changed them, and those that went come.
    pub fn take_back(&self, from: &Path, keep: &Keep) -> Result<Option<String>, String> {
        let Some(old) = undo::json::<file::Changed>(from, file::CHANGED)? else { return Ok(None) };
        let (list, clock) = (self.list.lock().unwrap(), Clock::now());
        let (mut step, mut stay, mut new) = (Step::default(), vec![], file::Changed::default());
        for came in old.came.iter().chain(old.came_past.iter().map(|p| &p.saved)) {
            match (list.find(came.id), list.past(came.id)) {
                (Some(now), _) if file::same(&now.saved, came) => {
                    step.take.push(came.id);
                    new.gone.push(now.saved.clone());
                }
                (Some(now), _) => stay.push(now.saved.title()),
                // It has gone off since.
                (_, Some(now)) if file::same(&now.saved, came) => {
                    step.take_past.push(came.id);
                    new.gone_past.push(now.clone());
                }
                _ => {}
            }
        }
        // After a crash they may still be here. And somebody else can have such a number by now.
        let with = |id: u64| list.find(id).map(|p| &p.saved).or(list.past(id).map(|p| &p.saved));
        let missing = |s: &Saved| with(s.id).is_none_or(|now| !file::same(now, s));
        step.put = old.gone.into_iter().filter(missing).collect();
        step.put_past = old.gone_past.into_iter().filter(|p| missing(&p.saved)).collect();
        let all = step.put.iter_mut().chain(step.put_past.iter_mut().map(|p| &mut p.saved));
        all.filter(|s| with(s.id).is_some()).zip(list.last_id + 1..).for_each(|(s, id)| s.id = id);
        // Saving needs room on the disk, and this may be the look whether everything is as it was after there was none.
        if step == Step::default() {
            keep.ready()?;
            return Ok(undo::staying(&stay));
        }
        (new.came, new.came_past) = (step.put.clone(), step.put_past.clone());
        keep.json(file::CHANGED, &new)?;
        let (gone, came) = (step.take.len() + step.take_past.len(), step.put.len() + step.put_past.len());
        self.commit_whole(list, step, clock, keep)?;
        let mut text = vec![];
        if gone > 0 {
            text.push(format!("{} that had come {} gone", several(gone, "reminder"), if gone == 1 { "is" } else { "are" }));
        }
        if came > 0 {
            text.push(format!("{} came back", several(came, "reminder")));
        }
        text.extend(undo::staying(&stay));
        Ok((!text.is_empty()).then(|| text.join(". ")))
    }

    /// "reminders": those that come, without the private ones, for other parts of the launcher and through them for plugins.
    pub fn list_for_others(&self) -> Value {
        let list = self.list.lock().unwrap();
        let mut all: Vec<&Saved> = list.pending.iter().map(|p| &p.saved).filter(|s| s.what.is_reminder() && !s.private).collect();
        all.sort_by_key(|s| s.due);
        let one = |s: &&Saved| {
            let repeats = s.repeat.as_ref().map(|rule| rule.to_string());
            json!({ "id": s.id.to_string(), "text": s.title(), "at": s.due / 1000, "repeats": repeats })
        };
        all.iter().map(one).collect()
    }

    /// "reminders.add": a plugin sets one. Its text begins with the name of the plugin: "Garden: water the roses". It is only ever shown, and
    /// always with this name in front.
    pub fn add_for_others(&self, data: &Value) -> Result<Value, String> {
        let clock = Clock::now();
        let text = data.get("text").and_then(Value::as_str).unwrap_or_default();
        let (by, name) = text.split_once(": ").unwrap_or(("Plugin", text));
        let (name, by) = (tidy(name), tidy(by));
        if name.is_empty() || by.is_empty() {
            return Err("a reminder needs a text".into());
        }
        let seconds = data.get("at").and_then(Value::as_f64).filter(|t| (0.0..=253_402_214_400.0).contains(t));
        let time = (seconds.ok_or("a reminder needs a time, in seconds since 1970")? * 1000.0) as i64;
        let mut saved = Saved { name, by: Some(by), ..commands::new(What::Reminder, time, clock) };
        match data.get("repeats") {
            None | Some(Value::Null) => {}
            Some(rule) => {
                let rule = rule.as_str().and_then(|rule| repeat::from(rule, &zoned(time)));
                let rule =
                    rule.ok_or("write how often like this: every day, every mon and thu 18:00, every 2 weeks, every month on the 1st")?;
                (saved.due, saved.repeat) = (rule.after(clock.wall), Some(rule));
            }
        }
        if saved.due <= clock.wall {
            return Err("the time of this reminder has passed already".into());
        }
        let mut list = self.list.lock().unwrap();
        list.room(std::slice::from_ref(&saved), &[])?;
        let id = list.add(saved, clock);
        self.save(&list);
        drop(list);
        self.wake();
        Ok(json!(id.to_string()))
    }
}

/// One went off that isn't an alarm, or an alarm whose time is long over.
fn remind(s: &Saved, missed: Option<(usize, i64)>, clock: Clock, engine: &Engine) {
    let (title, text) = (capital(&s.title()), text::went_off(s, missed, clock));
    let out = entry(s, engine);
    out.block(plain(&title, Tone::Good));
    out.dim(&text);
    out.block(again(s));
    engine.finish(&out, Ok(()));
    engine.send(Event::Notify { title, text, buttons: buttons(s, "Done") });
}

/// The last button takes a short word: that it is done, or that an alarm should stop.
fn buttons(s: &Saved, last: &str) -> Vec<(String, String)> {
    let line = |command, more| about(s, command, more);
    let snooze = ("In 10 minutes".into(), line("remind snooze", "10m"));
    let stop = (last.into(), line("remind done", ""));
    if s.what == What::Alarm { vec![stop, snooze] } else { vec![snooze, ("In an hour".into(), line("remind snooze", "1h")), stop] }
}

/// The entry of an alarm that doesn't ring any more.
fn hush(s: &Saved, out: &Output, why: &str, engine: &Engine) {
    out.set(1, plain(why, Tone::Dim));
    out.set(2, again(s));
    engine.finish(out, Ok(()));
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

#[cfg(test)]
mod tests;
