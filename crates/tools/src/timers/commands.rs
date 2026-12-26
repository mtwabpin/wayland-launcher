//! What can be typed after "remind", "reminders" and "alarm", and how "timer" stops one. A command makes a `Step` of what it was asked for, and
//! `commit` carries it out. So everything about reminders can be taken back.
use super::list::*;
use super::repeat::Repeat;
use super::text::*;
use super::when::{self, When};
use super::{Timers, plain};
use jiff::ZonedDateTime;
use launcher_core::saved::undo::Keep;
use launcher_core::{Action, Block, Call, Icon, Item, Kind, Output, Tone};
use std::sync::MutexGuard;
use std::sync::atomic::Ordering;

#[derive(Clone, Copy, PartialEq)]
pub enum Verb {
    List,
    Past,
    Undo,
    /// What rings gets quiet, everything else goes.
    Stop,
    Remove,
    Done,
    Snooze,
    Change,
}

/// Why a command did nothing.
pub enum No {
    /// It names nothing that is there. So "cancel the gym at 6pm" may be a reminder.
    Miss(String),
    Wrong(String),
}

impl From<String> for No {
    fn from(why: String) -> No {
        No::Wrong(why)
    }
}
impl From<&str> for No {
    fn from(why: &str) -> No {
        No::Wrong(why.into())
    }
}

pub fn is_reminder(command: &str) -> bool {
    matches!(command, "remind" | "reminders" | "alarm")
}

/// What the first word asks for, if it isn't the start of a new one.
pub fn verb(command: &str, rest: &str) -> Option<Verb> {
    let first = rest.split_whitespace().next().unwrap_or_default().to_lowercase();
    let verb = match first.as_str() {
        "" if command == "stopwatch" => return None,
        "" | "list" => Verb::List,
        "stop" => Verb::Stop,
        "cancel" | "remove" | "delete" => Verb::Remove,
        _ if !is_reminder(command) => return None,
        "off" => Verb::Stop,
        "rm" => Verb::Remove,
        "past" => Verb::Past,
        "undo" => Verb::Undo,
        "done" => Verb::Done,
        "snooze" | "again" => Verb::Snooze,
        "change" | "move" | "edit" => Verb::Change,
        _ => return None,
    };
    Some(verb)
}

/// "remind done #17", "reminders past remove #17"
pub fn by_number(command: &str, rest: &str) -> bool {
    verb(command, rest).is_some() && rest.split_whitespace().skip(1).take(2).any(|w| w.starts_with('#'))
}

/// The time and the text of a new one.
fn wish(command: &str, rest: &str, now: &ZonedDateTime) -> Result<(What, When, String), String> {
    let (what, example) = match command {
        "alarm" => (What::Alarm, "Write when, for example: alarm 7:00, or: alarm weekdays 6:30 gym"),
        _ => (What::Reminder, "Write when and what, for example: remind 15:30 call, or: remind tomorrow 9:00 water the plants"),
    };
    let found = when::read(&words_of(what, rest), now)?;
    let (when, name) = (found.when.ok_or(example)?, tidy(&found.name));
    if name.is_empty() && what == What::Reminder {
        return Err("Also write what to remind you of, for example: remind 15:30 call".into());
    }
    Ok((what, when, name))
}

/// With an alarm it is clear that a time comes first: "alarm 7", "alarm weekdays 7:00".
fn words_of(what: What, rest: &str) -> String {
    let (first, others) = rest.split_once(' ').unwrap_or((rest, ""));
    let more = match first.to_lowercase().as_str() {
        _ if what != What::Alarm => return rest.into(),
        "daily" => "every day",
        "weekday" | "weekdays" => "every weekday",
        "weekend" | "weekends" => "every weekend",
        hour if hour.len() <= 2 && hour.parse::<u8>().is_ok() => return format!("at {rest}"),
        _ => return rest.into(),
    };
    format!("{more} {others}")
}

/// When it rings first, and how it goes on.
fn due(when: When, clock: Clock) -> Result<(i64, Option<Repeat>), String> {
    let (due, repeat) = match when {
        When::Once(time) => (time.timestamp().as_millisecond(), None),
        When::Again(rule) => (rule.after(clock.wall), Some(rule)),
    };
    if due <= clock.wall {
        return Err(format!("{} has already passed", capital(&at(due, clock))));
    }
    Ok((due, repeat))
}

/// Whether this is a whole reminder, also when it begins with a word like "cancel".
pub fn is_whole(command: &str, rest: &str) -> bool {
    // That word alone is no name: "remind remove tomorrow" is a mistake.
    is_reminder(command) && wish(command, rest, &zoned(Clock::now().wall)).is_ok_and(|(_, _, name)| name.contains(' '))
}

/// What Enter on this line would do, for the list of results: the name, and when.
pub fn preview(command: &str, rest: &str) -> Option<(String, String)> {
    let clock = Clock::now();
    if !is_reminder(command) || verb(command, rest).is_some() {
        return None;
    }
    let (what, when, name) = wish(command, rest, &zoned(clock.wall)).ok()?;
    let (due, repeat) = due(when, clock).ok()?;
    let saved = Saved { name, repeat, ..new(what, due, clock) };
    Some((capital(&saved.title()), coming(&saved, clock)))
}

pub fn new(what: What, due: i64, clock: Clock) -> Saved {
    let (name, line) = (String::new(), "reminders".into());
    Saved { id: 0, what, name, line, start: clock.wall, due, private: false, repeat: None, by: None, rings: None }
}

/// The line that sets it, for the log: the one that was typed may have been about its change.
pub fn line(s: &Saved) -> String {
    format!("{} {}", if s.what == What::Alarm { "alarm" } else { "remind" }, definition(s))
}

/// The ones meant by "#17 …" or by their name, and what follows. The longest name wins. `past`: also the last one of this name that went off.
fn named<'a>(list: &List, text: &'a str, like: &dyn Fn(&Saved) -> bool, past: bool) -> Result<(Vec<u64>, &'a str), No> {
    if let Some(id) = text.strip_prefix('#') {
        let (id, rest) = id.split_once(' ').unwrap_or((id, ""));
        let there = |id: &u64| list.find(*id).is_some_and(|p| like(&p.saved)) || (past && list.past(*id).is_some());
        let id = id.parse().ok().filter(there).ok_or("This one isn't there any more. “reminders” lists those that come")?;
        return Ok((vec![id], rest.trim()));
    }
    let ends: Vec<usize> = text.char_indices().filter(|(_, c)| c.is_whitespace()).map(|(i, _)| i).chain([text.len()]).collect();
    for end in ends.into_iter().rev() {
        let wanted = text[..end].trim().trim_matches('"').to_lowercase();
        let is = |s: &Saved| !wanted.is_empty() && like(s) && [s.title(), s.name.clone()].iter().any(|n| n.to_lowercase() == wanted);
        let mut found: Vec<u64> = list.pending.iter().map(|p| &p.saved).filter(|s| is(s)).map(|s| s.id).collect();
        if found.is_empty() && past {
            found = list.past.iter().rev().map(|p| &p.saved).find(|s| is(s)).map(|s| s.id).into_iter().collect();
        }
        if !found.is_empty() {
            return Ok((found, text[end..].trim()));
        }
    }
    Err(No::Miss(format!("No timer or reminder is called “{text}”. “timer” lists them")))
}

/// The same for a command that is about one.
fn one<'a>(list: &List, text: &'a str) -> Result<(u64, &'a str), No> {
    match named(list, text, &|s| s.what.is_reminder(), true)? {
        (ids, rest) if ids.len() == 1 => Ok((ids[0], rest)),
        _ => Err("There are several with this name. “reminders” lists them: choose one there".into()),
    }
}

/// What rings now, or else what went off last.
fn latest(list: &List) -> Result<u64, No> {
    let ringing = list.pending.iter().find(|p| p.saved.rings.is_some()).map(|p| p.saved.id);
    let last = list.last_rang.filter(|id| list.past(*id).is_some());
    ringing.or(last).or(list.past.last().map(|p| p.saved.id)).ok_or("No reminder has gone off yet".into())
}

/// The user has seen it. One that repeats comes again all the same.
pub fn done(list: &List, id: u64) -> Option<Step> {
    let ticked = |saved: Saved| vec![Past { saved, done: true }];
    let past = list.past(id).map(|p| p.saved.clone());
    let Some(s) = list.find(id).map(|p| p.saved.clone()) else {
        return past.map(|p| Step { put_past: ticked(p), ..Step::default() });
    };
    let (take, quiet) = (vec![id], Saved { rings: None, ..s.clone() });
    match (s.rings, s.repeat.is_some()) {
        (Some(since), true) => Some(Step { take, put: vec![quiet], put_past: ticked(Saved { due: since, ..s }), ..Step::default() }),
        (Some(since), false) => Some(Step { take, put_past: ticked(Saved { due: since, ..s }), ..Step::default() }),
        (None, false) => Some(Step { take, put_past: ticked(quiet), ..Step::default() }),
        (None, true) => past.map(|p| Step { put_past: ticked(p), ..Step::default() }),
    }
}

/// Once more at this time. One that repeats stays as it is beside that.
fn snoozed(list: &List, id: u64, due: i64, clock: Clock) -> Option<Step> {
    let s = list.find(id).map(|p| &p.saved).or(list.past(id).map(|p| &p.saved))?;
    let mut again = Saved { due, start: clock.wall, rings: None, repeat: None, ..s.clone() };
    if s.repeat.is_none() {
        return Some(Step { take: vec![id], put: vec![again], take_past: vec![id], ..Step::default() });
    }
    (again.id, again.line) = (0, line(&again));
    let mut step = done(list, id).unwrap_or_default();
    step.put.push(again);
    Some(step)
}

impl Timers {
    /// Carries out what `verb` says about "remind …" and "alarm …", and the lists and stops of "timer …".
    pub fn act(&self, verb: Verb, call: &Call, out: &Output) -> Result<(), No> {
        let (command, rest) = (call.name.as_str(), call.rest.trim());
        let text = rest.split_once(char::is_whitespace).map_or("", |(_, text)| text.trim());
        let list = self.list.lock().unwrap();
        // The user pressed a button of a notification, and is somewhere else. Nothing about it needs to be in the log.
        let quiet = call.activation.outside && text.starts_with('#');
        match verb {
            Verb::List if !text.is_empty() && is_reminder(command) => return Err(No::Miss("Write only: reminders".into())),
            Verb::List => show(&list, command, out),
            Verb::Past => return self.past(list, text, out),
            Verb::Undo if text.is_empty() => return self.undo(list, out),
            Verb::Undo => return Err(No::Miss("Write only: remind undo".into())),
            Verb::Stop | Verb::Remove => return self.stop(list, verb, command, text, out),
            Verb::Done => return self.done(list, text, quiet, out),
            Verb::Snooze => return self.snooze(list, text, quiet, out),
            Verb::Change => return self.change(list, text, out),
        }
        Ok(())
    }

    /// "remind 15:30 call", "alarm 7:00"
    pub fn remind(&self, call: &Call, out: &Output) -> Result<(), String> {
        let clock = Clock::now();
        let (what, when, name) = wish(&call.name, call.rest.trim(), &zoned(clock.wall))?;
        let (due, repeat) = due(when, clock)?;
        let saved = Saved { name, repeat, line: call.line.clone(), private: out.private(), ..new(what, due, clock) };
        let (put, _) = self.commit(self.list.lock().unwrap(), Step { put: vec![saved], ..Step::default() }, clock)?;
        put.iter().for_each(|s| tell(s, clock, out));
        Ok(())
    }

    /// Returns what is new in the list, and what is gone from it.
    pub fn commit(&self, mut list: MutexGuard<List>, step: Step, clock: Clock) -> Result<(Vec<Saved>, Vec<Saved>), String> {
        list.room(&step.put, &step.take)?;
        let (back, gone) = list.apply(step, clock);
        let put = back.take.iter().filter_map(|id| list.find(*id)).map(|p| p.saved.clone()).collect();
        // The stop of a timer leaves it as it was.
        if back != Step::default() {
            list.undo = Some(back);
        }
        self.save(&list);
        drop(list);
        self.wake();
        gone.iter().for_each(|p| self.end(p));
        Ok((put, gone.into_iter().map(|p| p.saved).collect()))
    }

    /// The same for a backup, but when the list can't be saved nothing is different.
    pub(super) fn commit_whole(&self, mut list: MutexGuard<List>, step: Step, clock: Clock, keep: &Keep) -> Result<(), String> {
        keep.ready()?;
        let (back, gone) = list.apply(step, clock);
        if let Err(e) = self.files.save_whole(&list, keep) {
            list.apply(back, clock);
            return Err(e);
        }
        self.secret.store(list.any_private(), Ordering::Relaxed);
        if back != Step::default() {
            list.undo = Some(back);
        }
        drop(list);
        self.wake();
        gone.iter().for_each(|p| self.end(p));
        Ok(())
    }

    fn stop(&self, list: MutexGuard<List>, verb: Verb, command: &str, text: &str, out: &Output) -> Result<(), No> {
        let clock = Clock::now();
        let mine = |s: &Saved| match command {
            "alarm" => s.what == What::Alarm,
            command => s.what.is_reminder() || !is_reminder(command),
        };
        let all: Vec<&Saved> = list.pending.iter().map(|p| &p.saved).filter(|s| mine(s)).collect();
        let every = text.eq_ignore_ascii_case("all");
        let ids: Vec<u64> = match text {
            "" if verb == Verb::Stop && all.iter().any(|s| s.rings.is_some()) => {
                all.iter().filter(|s| s.rings.is_some()).map(|s| s.id).collect()
            }
            _ if all.is_empty() && (every || text.is_empty()) => {
                let what = match command {
                    "alarm" => "there is no alarm",
                    command if is_reminder(command) => "there is no reminder",
                    _ => "no timer is running",
                };
                return Err(format!("Nothing to stop: {what}").into());
            }
            "" if all.len() > 1 => return Err(format!("There are several. Write which one, or: {command} stop all").into()),
            _ if every || text.is_empty() => all.iter().map(|s| s.id).collect(),
            _ => match named(&list, text, &mine, false)? {
                (ids, "") => ids,
                _ => return Err(No::Miss(format!("No timer or reminder is called “{text}”. “timer” lists them"))),
            },
        };
        let mut step = Step::default();
        for s in ids.iter().filter_map(|id| list.find(*id)).map(|p| &p.saved) {
            step.take.push(s.id);
            if let Some(since) = s.rings {
                step.put_past.push(Past { saved: Saved { due: since, ..s.clone() }, done: true });
                if s.repeat.is_some() && verb == Verb::Stop && !every {
                    step.put.push(Saved { rings: None, ..s.clone() });
                }
            }
        }
        let (stay, gone) = self.commit(list, step, clock)?;
        for s in &stay {
            out.text(&format!("{} is quiet. Again at {}", capital(&s.title()), at(s.due, clock)));
        }
        let gone: Vec<&Saved> = gone.iter().filter(|g| !stay.iter().any(|s| s.id == g.id)).collect();
        if !gone.is_empty() {
            let word = if is_reminder(command) && verb == Verb::Remove { "Removed" } else { "Stopped" };
            out.text(&format!("{word}: {}", gone.iter().map(|s| capital(&s.title())).collect::<Vec<_>>().join(", ")));
            if is_reminder(command) {
                out.dim("“remind undo” takes that back");
            }
        }
        Ok(())
    }

    fn done(&self, list: MutexGuard<List>, text: &str, quiet: bool, out: &Output) -> Result<(), No> {
        let id = match text {
            "" => latest(&list)?,
            _ => match one(&list, text)? {
                (id, "") => id,
                _ => return Err(No::Miss(format!("No reminder is called “{text}”. “reminders” lists them"))),
            },
        };
        let clock = Clock::now();
        let title = list.find(id).map(|p| p.saved.title()).or(list.past(id).map(|p| p.saved.title())).unwrap_or_default();
        let step = done(&list, id).ok_or_else(|| format!("{} hasn't gone off yet", capital(&title)))?;
        self.commit(list, step, clock)?;
        if quiet {
            out.forget();
        }
        out.text(&format!("Done: {title}"));
        Ok(())
    }

    fn snooze(&self, list: MutexGuard<List>, text: &str, quiet: bool, out: &Output) -> Result<(), No> {
        let clock = Clock::now();
        const HOW_LONG: &str = "Write how long or until when, for example: remind snooze 20m, or: remind snooze tomorrow 9:00";
        let (id, rest) = match text {
            "" => (latest(&list)?, ""),
            _ => match (one(&list, text), when::read(text, &zoned(clock.wall))) {
                // Only a time: it is about the last one.
                (Err(No::Miss(_)), Ok(when::Wish { when: Some(_), name })) if name.is_empty() => (latest(&list)?, text),
                (found, _) => found?,
            },
        };
        let time = |text: &str| match when::read(text, &zoned(clock.wall))? {
            when::Wish { when: Some(When::Once(time)), name } if name.is_empty() => Ok(time),
            _ => Err(HOW_LONG.to_string()),
        };
        let due = match rest {
            "" => clock.wall + 10 * MINUTE,
            _ => due(When::Once(time(rest)?), clock)?.0,
        };
        let step = snoozed(&list, id, due, clock).ok_or("This one isn't there any more")?;
        let (put, _) = self.commit(list, step, clock)?;
        if quiet {
            out.forget();
        }
        put.iter().filter(|s| s.due == due).for_each(|s| tell(s, clock, out));
        Ok(())
    }

    /// A new time, a new text, or both.
    fn change(&self, list: MutexGuard<List>, text: &str, out: &Output) -> Result<(), No> {
        let clock = Clock::now();
        let (id, rest) = match text {
            "" => return Err("Write which one and what is new, for example: remind change rent tomorrow 9:00".into()),
            _ => one(&list, text)?,
        };
        let there = list.find(id).map(|p| p.saved.clone());
        let over = there.is_none();
        let Some(mut s) = there.or(list.past(id).map(|p| p.saved.clone())) else { return Err("This one isn't there any more".into()) };
        let title = capital(&s.title());
        if rest.is_empty() {
            return Err(format!("Write what is new for “{title}”: a time, a text, or both").into());
        }
        let wish = when::read(&words_of(s.what, rest), &zoned(clock.wall))?;
        match (wish.when, &s.repeat) {
            (Some(When::Once(_)), Some(rule)) if !over => {
                let rule = rule.to_string();
                return Err(format!("“{title}” repeats, {rule}. Write how often too, for example: every day 9:00. Or remove it").into());
            }
            (None, _) if over => return Err(format!("“{title}” went off already. Write a new time too").into()),
            (Some(when), _) => (s.due, s.repeat) = due(when, clock)?,
            (None, _) => {}
        }
        let mut step = Step::default();
        if let Some(since) = s.rings.take() {
            step.put_past = vec![Past { saved: Saved { due: since, ..s.clone() }, done: true }];
        }
        if !wish.name.is_empty() {
            s.name = tidy(&wish.name);
        }
        s.start = clock.wall;
        s.line = line(&s);
        step.take.push(id);
        step.put.push(s);
        if over {
            step.take_past.push(id);
        }
        let (put, _) = self.commit(list, step, clock)?;
        put.iter().for_each(|s| tell(s, clock, out));
        Ok(())
    }

    fn past(&self, list: MutexGuard<List>, text: &str, out: &Output) -> Result<(), No> {
        let clock = Clock::now();
        let (word, rest) = text.split_once(' ').unwrap_or((text, ""));
        let take_past: Vec<u64> = match word.to_lowercase().as_str() {
            "" | "list" if rest.is_empty() => {
                show_past(&list, clock, out);
                return Ok(());
            }
            "clear" if rest.is_empty() || rest == "all" => list.past.iter().map(|p| p.saved.id).collect(),
            "remove" | "delete" | "clear" => match named(&list, rest.trim(), &|_| false, true) {
                Ok((ids, "")) => ids,
                // Its name: only those that went off count here.
                _ => {
                    let wanted = rest.trim().trim_matches('"').to_lowercase();
                    let same = |p: &&Past| p.saved.title().to_lowercase() == wanted || p.saved.name.to_lowercase() == wanted;
                    list.past.iter().filter(same).map(|p| p.saved.id).collect()
                }
            },
            _ => return Err(No::Miss("Write “reminders past”, or “reminders past clear”".into())),
        };
        if take_past.is_empty() {
            return Err(if rest.is_empty() {
                "None has gone off".into()
            } else {
                format!("None of this name went off: “{rest}”").into()
            });
        }
        let count = take_past.len();
        self.commit(list, Step { take_past, ..Step::default() }, clock)?;
        out.text(&format!("Removed: {}", several(count, "past reminder")));
        out.dim("“remind undo” takes that back");
        Ok(())
    }

    fn undo(&self, list: MutexGuard<List>, out: &Output) -> Result<(), No> {
        let clock = Clock::now();
        let step = list.undo.clone().ok_or("There is nothing to undo")?;
        let (past, takes) = (step.put_past.len(), step.take_past.len());
        let (put, gone) = self.commit(list, step, clock)?;
        if put.is_empty() && gone.is_empty() && past + takes == 0 {
            return Err("There is nothing to undo any more: it went off meanwhile".into());
        }
        out.text("Undone");
        for s in &put {
            out.dim(&format!("{}: {}", capital(&s.title()), if s.due > clock.wall { coming(s, clock) } else { "its time is over".into() }));
        }
        for s in gone.iter().filter(|g| !put.iter().any(|s| s.id == g.id)) {
            out.dim(&format!("{}: not in the list any more", capital(&s.title())));
        }
        if put.is_empty() && past > 0 {
            out.dim("“reminders past” shows it again");
        }
        Ok(())
    }
}

/// "Rent", and when it comes.
fn tell(s: &Saved, clock: Clock, out: &Output) {
    out.text(&capital(&s.title()));
    out.dim(&coming(s, clock));
}

// ---------- rows ----------

/// A command about this one. A space in front keeps what is private out of the log. The name isn't in it: what a plugin has written, or what has a
/// sign like "&&" in it, must not become a part of a line that runs.
pub fn about(s: &Saved, command: &str, more: &str) -> String {
    format!("{}{command} #{}{}{more}", if s.private { " " } else { "" }, s.id, if more.is_empty() { "" } else { " " })
}

fn row(id: String, title: String, subtitle: String, action: Action, more: Vec<(&str, Action)>) -> Item {
    Item {
        id,
        title,
        subtitle,
        icon: Icon::Builtin("history".into()),
        kind: Kind::Event,
        matched: vec![],
        score: 0,
        action,
        more: more.into_iter().map(|(name, action)| (name.into(), action)).collect(),
        choice: Default::default(),
        provider: String::new(),
    }
}

/// What to do with one that went off, in its entry and among the past ones.
fn choices(s: &Saved) -> Vec<(&'static str, Action)> {
    let run = |command, more| Action::Run(about(s, command, more));
    vec![
        ("In 10 minutes", run("remind snooze", "10m")),
        ("In an hour", run("remind snooze", "1h")),
        ("Another time", Action::Fill(format!("{} ", about(s, "remind again", "")))),
        ("Done", run("remind done", "")),
    ]
}

/// Below the text of one that went off.
pub fn again(s: &Saved) -> Block {
    let mut all = choices(s);
    let (_, first) = all.remove(0);
    Block::List(vec![row(format!("again:{}", s.id), "Again in 10 minutes".into(), String::new(), first, all)])
}

/// Below an alarm that rings. The window knows one by the first word of this row.
pub fn ringing(s: &Saved) -> Block {
    let mut all = choices(s);
    let (_, stop) = all.remove(3);
    Block::List(vec![row(format!("stop:{}", s.id), "Stop".into(), String::new(), stop, all)])
}

fn show(list: &List, command: &str, out: &Output) {
    let clock = Clock::now();
    let (none, like): (&str, fn(&Saved) -> bool) = match command {
        "alarm" => ("No alarms", |s| s.what == What::Alarm),
        command if is_reminder(command) => ("No reminders", |s| s.what.is_reminder()),
        _ => ("No timers and no reminders", |_| true),
    };
    let mut all: Vec<&Pending> = list.pending.iter().filter(|p| like(&p.saved)).collect();
    all.sort_by_key(|p| p.saved.due);
    if all.is_empty() {
        out.text(none);
    } else {
        out.block(Block::List(all.into_iter().map(|p| pending_row(list, p, clock)).collect()));
    }
    let open = list.past.iter().filter(|p| !p.done && like(&p.saved)).count();
    if open > 0 && is_reminder(command) {
        out.dim(&format!("{open} went off and {} not done yet: “reminders past”", if open == 1 { "is" } else { "are" }));
    }
}

fn pending_row(list: &List, p: &Pending, clock: Clock) -> Item {
    let (s, title) = (&p.saved, capital(&p.saved.title()));
    let id = format!("timer:{}", s.id);
    if s.what.is_reminder() {
        let remove = Action::Run(about(s, "remind remove", ""));
        return match s.rings {
            Some(since) => {
                let mut more = choices(s);
                let (_, stop) = more.remove(3);
                more.push(("Remove", remove));
                row(id, title, format!("Rings since {}", at(since, clock)), stop, more)
            }
            None => row(id, title, coming(s, clock), Action::Fill(change(s)), vec![("Remove", remove)]),
        };
    }
    let until = at(s.due, clock);
    let subtitle = match s.what {
        What::Timer => format!("{} left, until {until}", p.count(clock)),
        _ => format!("{} since {}", p.count(clock), at(s.start, clock)),
    };
    // Its name where that is enough. The row is still there when nothing private is left.
    let simple = |c: char| c.is_alphanumeric() || c == ' ';
    let same = list.pending.iter().filter(|o| o.saved.title().eq_ignore_ascii_case(&s.title())).count();
    let stop = match s.title() {
        name if same == 1 && name.chars().all(simple) => format!("{}timer stop {name}", if s.private { " " } else { "" }),
        _ => about(s, "timer stop", ""),
    };
    Item {
        kind: Kind::Command,
        icon: Icon::Builtin("command".into()),
        ..row(id, title, subtitle, Action::Fill(stop.clone()), vec![("Stop", Action::Run(stop))])
    }
}

/// The line that changes it, with what it says now.
pub fn change(s: &Saved) -> String {
    about(s, "remind change", &definition(s))
}

fn show_past(list: &List, clock: Clock, out: &Output) {
    if list.past.is_empty() {
        return out.text("No reminder has gone off lately");
    }
    let one = |p: &Past| {
        let (title, s) = (capital(&p.saved.title()), &p.saved);
        let mut more = choices(s);
        let (_, again) = more.remove(2);
        if p.done {
            more.pop();
        }
        more.push(("Remove", Action::Run(about(s, "reminders past remove", ""))));
        row(format!("past:{}", s.id), title, past(p, clock), again, more)
    };
    out.block(Block::List(list.past.iter().rev().map(one).collect()));
    out.block(plain("Enter: again at another time. “reminders past clear” removes all", Tone::Dim));
}
