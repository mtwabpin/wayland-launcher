//! What waits for its time: timers, reminders and alarms. When each is due, and what becomes of it. Nothing here knows the log or the disk.
use super::repeat::Repeat;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use launcher_core::{Output, entry::clean};
use rustix::time::{ClockId, clock_gettime};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::mpsc::Sender;

/// In the file that drop 7 knows. It reads no more than these.
pub const MOST: usize = 100;
/// Alarms, those that repeat, and those of plugins.
pub const MOST_KEPT: usize = 200;
/// Of one plugin.
const MOST_OF_ONE: usize = 50;
const MOST_PAST: usize = 200;
/// A name isn't a novel.
const LONGEST_NAME: usize = 500;
pub const MINUTE: i64 = 60_000;
/// An alarm rings each minute, this long.
pub const RINGS: i64 = 10 * MINUTE;
const NEVER: i64 = i64::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum What {
    Timer,
    Reminder,
    Stopwatch,
    Alarm,
}

impl What {
    pub fn is_reminder(self) -> bool {
        matches!(self, What::Reminder | What::Alarm)
    }
}

/// All times in milliseconds, on the clock since 1970.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    /// Buttons and rows name it by this. 0: `List::add` gives it one.
    pub id: u64,
    pub what: What,
    pub name: String,
    /// The line that was typed.
    pub line: String,
    /// When it was set. For one that repeats: when it rang last.
    pub start: i64,
    /// For a stopwatch the same as `start`.
    pub due: i64,
    /// This file is the only one that may hold it: nothing about it goes into the log on the disk.
    #[serde(default)]
    pub private: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<Repeat>,
    /// The name of the plugin that has set it: its text comes from a stranger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// An alarm that rings now: for which time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rings: Option<i64>,
}

impl Saved {
    /// What it is called everywhere, with the plugin in front.
    pub fn title(&self) -> String {
        let name = match self.what {
            _ if !self.name.is_empty() => self.name.clone(),
            What::Timer => format!("{} timer", self.length()),
            What::Reminder => "Reminder".into(),
            What::Alarm => "Alarm".into(),
            What::Stopwatch => "Stopwatch".into(),
        };
        self.by.iter().map(|by| format!("{by}: ")).chain([name]).collect()
    }
    pub fn length(&self) -> String {
        crate::dates::short_length((self.due - self.start + 500) / 1000)
    }
    /// Whether drop 7 can read it, and keeps all of it when it writes its file again.
    pub fn is_old(&self) -> bool {
        self.what != What::Alarm && self.repeat.is_none() && self.by.is_none()
    }
}

/// How a name is kept, whoever it comes from.
pub fn tidy(name: &str) -> String {
    clean(&name.split_whitespace().collect::<Vec<_>>().join(" ")).chars().take(LONGEST_NAME).collect()
}

pub struct Pending {
    pub saved: Saved,
    /// `due` on a clock that nobody sets and that goes on while the computer sleeps.
    pub steady: i64,
    pub live: Option<Live>,
    /// The entry in the log of an alarm that rings.
    pub ring: Option<Output>,
    /// When an alarm rang last. None: not since the launcher started.
    rang: Option<i64>,
}

/// Its entry in the log, counting while the window is open. Dropping `_done` ends the entry.
pub struct Live {
    pub out: Output,
    /// The count, with a line of small type after it. Other commands of the same line may have written before it.
    pub block: usize,
    pub _done: Sender<()>,
}

/// A reminder that went off, at its `due`. Of one that repeats only the last time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Past {
    #[serde(flatten)]
    pub saved: Saved,
    /// The user has said so. Otherwise it may not have been seen.
    #[serde(default)]
    pub done: bool,
}

#[derive(Clone, Copy)]
pub struct Clock {
    pub wall: i64,
    pub steady: i64,
}

impl Clock {
    pub fn now() -> Clock {
        let read = |id| {
            let t = clock_gettime(id);
            t.tv_sec * 1000 + t.tv_nsec / 1_000_000
        };
        Clock { wall: read(ClockId::Realtime), steady: read(ClockId::Boottime) }
    }
}

pub fn zoned(ms: i64) -> ZonedDateTime {
    Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned_datetime(TimeZone::system())
}

impl Repeat {
    /// `next` for milliseconds. At the end of the calendar there is none.
    pub fn after(&self, ms: i64) -> i64 {
        self.next(&zoned(ms)).map_or(NEVER, |t| t.timestamp().as_millisecond())
    }
}

/// Something is due, or over. `saved.due` is the time that it is about.
pub enum News {
    Timer(Pending),
    /// `missed`: how often it couldn't ring before that, and since when.
    Reminder {
        saved: Saved,
        missed: Option<(usize, i64)>,
    },
    /// An alarm rings. `again`: it has an entry in the log already.
    Ring {
        saved: Saved,
        again: bool,
    },
    /// Nobody has stopped it, or it is time for the next one.
    Quiet {
        saved: Saved,
        ring: Option<Output>,
    },
}

/// A change of the list: what goes and what comes. The way back is a step too.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    pub take: Vec<u64>,
    pub put: Vec<Saved>,
    pub take_past: Vec<u64>,
    pub put_past: Vec<Past>,
}

#[derive(Default)]
pub struct List {
    pub pending: Vec<Pending>,
    /// The last one at the end.
    pub past: Vec<Past>,
    pub last_id: u64,
    pub undo: Option<Step>,
    /// Which one went off last.
    pub last_rang: Option<u64>,
    /// Pending and past ones that a newer version has written. They stay in the file as they are.
    pub strange: [Vec<Value>; 2],
}

impl List {
    /// Keeps its id, unless it has none or another one has it.
    pub fn add(&mut self, mut saved: Saved, clock: Clock) -> u64 {
        if saved.id == 0 || self.find(saved.id).is_some() {
            saved.id = self.last_id + 1;
        }
        self.last_id = self.last_id.max(saved.id);
        let (id, steady) = (saved.id, clock.steady.saturating_add(saved.due.saturating_sub(clock.wall)));
        self.pending.push(Pending { steady, saved, live: None, ring: None, rang: None });
        id
    }

    pub fn find(&self, id: u64) -> Option<&Pending> {
        self.pending.iter().find(|p| p.saved.id == id)
    }
    pub fn past(&self, id: u64) -> Option<&Past> {
        self.past.iter().find(|p| p.saved.id == id)
    }

    /// Whether there is room for these, when others go for them.
    pub fn room(&self, put: &[Saved], take: &[u64]) -> Result<(), String> {
        let count = |like: &dyn Fn(&Saved) -> bool| {
            let stay = self.pending.iter().map(|p| &p.saved).filter(|s| !take.contains(&s.id));
            stay.chain(put).filter(|s| like(s)).count()
        };
        for new in put {
            if new.by.is_some() && count(&|s| s.by == new.by) > MOST_OF_ONE {
                return Err(format!("There are already {MOST_OF_ONE} reminders of this plugin"));
            }
            let (most, kind) = if new.is_old() { (MOST, "timers and reminders") } else { (MOST_KEPT, "alarms and reminders that repeat") };
            if count(&|s| s.is_old() == new.is_old()) > most {
                return Err(format!("There are already {most} {kind}. Stop some first, “timer” lists them"));
            }
        }
        Ok(())
    }

    pub fn went_off(&mut self, saved: Saved, done: bool) {
        self.last_id = self.last_id.max(saved.id);
        self.past.retain(|p| p.saved.id != saved.id);
        self.past.push(Past { saved: Saved { rings: None, ..saved }, done });
        self.past.sort_by_key(|p| p.saved.due);
        self.past.drain(..self.past.len().saturating_sub(MOST_PAST));
    }

    /// Returns the way back, which leaves out timers, and what was taken out of the list.
    pub fn apply(&mut self, step: Step, clock: Clock) -> (Step, Vec<Pending>) {
        let mut back = Step::default();
        let (gone, stay) = std::mem::take(&mut self.pending).into_iter().partition(|p| step.take.contains(&p.saved.id));
        let gone: Vec<Pending> = gone;
        self.pending = stay;
        back.put = gone.iter().map(|p| p.saved.clone()).filter(|s| s.what.is_reminder()).collect();
        let again = step.put_past.iter().map(|p| p.saved.id);
        let past: Vec<u64> = step.take_past.iter().copied().chain(again).collect();
        (back.put_past, self.past) = std::mem::take(&mut self.past).into_iter().partition(|p| past.contains(&p.saved.id));
        back.take = step.put.into_iter().map(|s| self.add(s, clock)).collect();
        back.take_past = step.put_past.iter().map(|p| p.saved.id).collect();
        step.put_past.into_iter().for_each(|p| self.went_off(p.saved, p.done));
        (back, gone)
    }

    pub fn any_private(&self) -> bool {
        let undo = self.undo.iter().flat_map(|u| u.put.iter().chain(u.put_past.iter().map(|p| &p.saved)));
        self.pending.iter().map(|p| &p.saved).chain(self.past.iter().map(|p| &p.saved)).chain(undo).any(|s| s.private)
    }

    /// Take out what is due. Also moves the times of timers along when somebody has set the clock, and tells if there is something to save.
    pub fn take_due(&mut self, clock: Clock) -> (Vec<News>, bool) {
        let (mut news, mut changed) = (vec![], false);
        for mut p in std::mem::take(&mut self.pending) {
            if p.saved.what.is_reminder() {
                let before = news.len();
                let (stays, moved) = p.turn(clock.wall, &mut news);
                changed |= moved;
                for one in &news[before..] {
                    self.last_rang = Some(p.saved.id);
                    if let News::Reminder { saved, .. } | News::Ring { saved, .. } = one
                        && moved
                    {
                        self.went_off(saved.clone(), false);
                    }
                }
                if stays {
                    self.pending.push(p);
                }
                continue;
            }
            let due = clock.wall + p.steady - clock.steady;
            // The two clocks always differ a little.
            if (due - p.saved.due).abs() > 1000 {
                p.saved.start += due - p.saved.due;
                p.saved.due = due;
                changed = true;
            }
            if p.saved.what == What::Timer && p.left(clock) <= 0 {
                changed = true;
                news.push(News::Timer(p));
            } else {
                self.pending.push(p);
            }
        }
        (news, changed)
    }

    /// The next time on the clock when a reminder has something to do.
    pub fn next(&self) -> Option<i64> {
        self.pending.iter().filter(|p| p.saved.what.is_reminder()).map(Pending::next).min()
    }
}

impl Pending {
    /// Until it is due. Below 0 for a stopwatch: that long it has been going.
    pub fn left(&self, clock: Clock) -> i64 {
        if self.saved.what.is_reminder() { self.saved.due.saturating_sub(clock.wall) } else { self.steady.saturating_sub(clock.steady) }
    }

    /// "9:59", what the log shows now.
    pub fn count(&self, clock: Clock) -> String {
        let left = self.left(clock);
        let seconds = if self.saved.what == What::Stopwatch { -left / 1000 } else { (left + 999) / 1000 };
        digits(seconds.max(0))
    }

    fn next(&self) -> i64 {
        // A single alarm that rings has had its time.
        let due = if self.saved.rings.is_some() && self.saved.repeat.is_none() { NEVER } else { self.saved.due };
        self.next_ring().map_or(due, |ring| ring.min(due))
    }
    fn next_ring(&self) -> Option<i64> {
        let since = self.saved.rings?;
        Some(self.rang.map_or(since, |rang| since + ((rang - since).div_euclid(MINUTE) + 1) * MINUTE))
    }

    /// What happens to a reminder at this time. Returns whether it stays in the list, and whether there is something to save.
    fn turn(&mut self, now: i64, news: &mut Vec<News>) -> (bool, bool) {
        let mut changed = false;
        if let Some(rule) = &self.saved.repeat {
            // It rang while the clock was far ahead. A few minutes don't count, or it would ring twice.
            if self.saved.start > now + 60 * MINUTE {
                self.saved.start = now;
            }
            // Anew each time, because the user may be in another time zone now.
            let due = rule.after(self.saved.start);
            changed = due != self.saved.due;
            self.saved.due = due;
        }
        let once = self.saved.repeat.is_none();
        if let Some(since) = self.saved.rings {
            // Its time is over, or the clock was set back, or the next one is there.
            if now >= since + RINGS || now < since - MINUTE || (!once && self.saved.due <= now) {
                self.saved.rings = None;
                changed = true;
                news.push(News::Quiet { saved: Saved { due: since, ..self.saved.clone() }, ring: self.ring.take() });
                if once {
                    return (false, true);
                }
            } else {
                if self.next_ring().is_some_and(|ring| ring <= now) {
                    self.rang = Some(now);
                    news.push(News::Ring { saved: Saved { due: since, ..self.saved.clone() }, again: self.ring.is_some() });
                }
                return (true, changed);
            }
        }
        if self.saved.due > now {
            return (true, changed);
        }
        // It rings once for all the times that the computer was off. The limit is for more than a year with many times a day.
        let first = self.saved.due;
        let (mut last, mut times) = (first, 0);
        if let Some(rule) = &self.saved.repeat {
            while let Some(next) = Some(rule.after(last)).filter(|next| *next <= now && times < 5000) {
                (last, times) = (next, times + 1);
            }
            self.saved.start = now;
            self.saved.due = rule.after(now);
        }
        let about = Saved { due: last, ..self.saved.clone() };
        if self.saved.what == What::Alarm && now - last < RINGS {
            self.saved.rings = Some(last);
            self.rang = Some(now);
            news.push(News::Ring { saved: about, again: false });
            return (true, true);
        }
        news.push(News::Reminder { saved: about, missed: (times > 0).then_some((times, first)) });
        (!once, true)
    }
}

/// 3725 becomes 1:02:05
pub fn digits(seconds: i64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}
