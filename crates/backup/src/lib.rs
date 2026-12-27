//! One file with what the user would miss: settings, log, plugins and their data, without secrets. `backup` makes it, now or on a schedule, and
//! brings it back.
//!
//! What belongs into it is only known by the parts themselves (`Provider::save` and `restore`). Here is the file (`archive.rs`), the making
//! (`make.rs`), what is remembered about it (`record.rs`), how one comes back (`restore.rs`), and how that is taken back (`undo.rs`).
#![deny(clippy::print_stderr)] // Use `launcher_core::complain`.
mod archive;
mod make;
mod page;
mod record;
mod restore;
#[cfg(test)]
mod testing;
mod undo;

use launcher_core::config::{self, Config, Every};
use launcher_core::{
    Activation, Alarm, Block, By, Call, CommandInfo, Engine, Line, Output, PageEvent, Provider, Source, Tone, complain, lock, paths,
    sentence,
};
use make::{LEFT_OUT, Outcome, TYPED, WRITTEN, Work, now, size};
use page::{FILE, FILES, PIECES, SETTINGS, Say, full, word};
use record::{Record, Turn};
use restore::Opened;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::DirBuilder;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

const ID: &str = "backup";
const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;
/// After the start of the launcher there is more important work, such as the login of the user.
const AFTER_START: i64 = 2 * MINUTE;
/// After one that failed.
const AGAIN: i64 = 60 * MINUTE;
/// When another launcher is at it.
const OTHERS: i64 = 10 * MINUTE;
/// The user waits so long for another launcher.
const PATIENCE: Duration = Duration::from_secs(20);
/// A start of the launcher waits only so long. The other one needs less than a second, if it doesn't restore something large.
const AT_START: Duration = Duration::from_secs(3);
const NOTHING: &str = "nothing was restored here in the last 7 days, so there is nothing to undo";

#[derive(Clone)]
pub struct Backup(Arc<Inner>);

struct Inner {
    /// The launcher's own folder for all of this.
    place: PathBuf,
    after_start: i64,
    engine: OnceLock<Weak<Engine>>,
    /// None before the first look at the settings.
    config: Mutex<Option<config::Backup>>,
    alarm: OnceLock<Alarm>,
    /// What counts when the record can't be written, because the disk is full for example.
    memory: Mutex<Memory>,
    pages: Mutex<Pages>,
    /// The log says already that something can't be taken back.
    told: AtomicBool,
    /// Something was cut off, and can't be taken back yet.
    half: AtomicBool,
    /// Which start of a launcher this is.
    start: u64,
}

#[derive(Clone, Copy, Default)]
struct Memory {
    last: i64,
    tried: i64,
    told: bool,
}

#[derive(Default)]
struct Pages {
    last: u64,
    main: Option<u64>,
    /// `backup now` had no folder to go to: make it as soon as there is one.
    then_now: bool,
    question: Option<(u64, Question)>,
}

enum Question {
    Restore(Opened),
    /// What the page has shown: meanwhile another launcher may have changed that.
    Undo(undo::Last),
}

/// Nobody else makes or restores a backup, and what a launcher that was killed has left was looked after.
struct Alone {
    record: Record,
    /// What was done about that, for the user. An error: something is still there by half.
    settled: Result<Option<String>, String>,
    _turn: Turn,
}

impl Default for Backup {
    fn default() -> Backup {
        Backup::new(paths::state().join(ID), AFTER_START)
    }
}

impl Backup {
    fn new(place: PathBuf, after_start: i64) -> Backup {
        Backup(Arc::new(Inner {
            place,
            after_start,
            engine: OnceLock::new(),
            config: Mutex::default(),
            alarm: OnceLock::new(),
            memory: Mutex::default(),
            pages: Mutex::default(),
            told: AtomicBool::new(false),
            half: AtomicBool::new(false),
            start: launcher_core::saved::undo::number(),
        }))
    }

    /// At the very start, before any part reads its files: a launcher that was killed may have left something by half. If there is nothing, this is one
    /// look at the disk. If another launcher is already about to put it right, this waits for it, or the parts would read what is no longer true soon.
    pub fn begin(&self) -> Begin {
        let is_cut_off = || undo::is_cut_off(&self.0.place);
        if !is_cut_off() {
            return Begin::Whole;
        }
        match Turn::take(&self.0.place, AT_START, &|| false) {
            Ok(turn) if is_cut_off() => Begin::Ours(turn),
            Ok(_) => Begin::Whole,
            Err(_) => Begin::Others,
        }
    }
    /// Once all parts have started, and before the user can change anything: what they do from now on must not be taken back with it.
    pub fn settle(&self, begin: Begin) {
        let Ok(engine) = self.0.engine() else { return };
        match begin {
            Begin::Whole => {}
            Begin::Ours(turn) => drop(self.0.with(&engine, turn)), // The log says what came of it.
            Begin::Others => engine.skip_numbers(),
        }
    }
}

/// What a launcher finds at its start. While it has its turn, others that start wait.
pub enum Begin {
    /// Everything is as it should be.
    Whole,
    /// Something was done by half, and this launcher puts it right.
    Ours(Turn),
    /// Another one does that, and it takes long.
    Others,
}

/// When the next one by the schedule is due.
fn due(every: Every, record: &Record, memory: Memory, now: i64) -> Option<i64> {
    let length = match every {
        Every::Off => return None,
        Every::Daily => DAY,
        Every::Weekly => 7 * DAY,
    };
    // Far in the future: the clock was wrong then.
    let real = |at: i64| if at > now + DAY { 0 } else { at };
    let (last, tried) = (real(record.last.max(memory.last)), real(record.tried.max(memory.tried)));
    let again = if tried > last { tried + AGAIN } else { 0 };
    Some((last + length).max(again))
}

impl Inner {
    fn engine(&self) -> Result<Arc<Engine>, String> {
        self.engine.get().and_then(Weak::upgrade).ok_or_else(|| "the launcher is about to end".into())
    }
    fn config(&self) -> config::Backup {
        lock(&self.config).clone().unwrap_or(Config::default().backup)
    }

    /// Every use of this part begins here.
    fn alone(&self, engine: &Engine, patience: Duration, stop: &dyn Fn() -> bool) -> Result<Alone, String> {
        Ok(self.with(engine, Turn::take(&self.place, patience, stop)?))
    }
    fn with(&self, engine: &Engine, turn: Turn) -> Alone {
        if let Err(e) = Work::tidy(&self.place) {
            complain(format!("what an older backup has left can't be deleted: {e}"));
        }
        // Read only now: a launcher in another session may just have made one.
        let mut record = Record::read(&self.place);
        if !record.parts.is_empty() {
            make::tidy_parts(&mut record);
            record.write(&self.place).unwrap_or_else(|e| complain(e));
        }
        let settled = undo::settle(engine, &self.place, self.start).map_err(|e| sentence(&e));
        match &settled {
            Ok(Some(text)) => drop(engine.notice(ID, vec![Line::toned(&sentence(text), Tone::Warn)])),
            Err(e) if !self.told.swap(true, Relaxed) => {
                let more = Line::toned("It is tried again by itself, and with every use of “backup”.", Tone::Dim);
                engine.notice(ID, vec![Line::toned(e, Tone::Error), more]);
            }
            _ => {}
        }
        self.half.store(settled.is_err(), Relaxed);
        self.trouble(engine, &record);
        Alone { record, settled, _turn: turn }
    }

    /// What the window shows as long as it is so, also when the settings leave out the log.
    fn trouble(&self, engine: &Engine, record: &Record) {
        let config = self.config();
        let on = config.every != Every::Off && !config.folder.is_empty();
        let text = if self.half.load(Relaxed) {
            "A restore was cut off and can't be taken back yet. “backup” says why"
        } else if on && (record.told || lock(&self.memory).told) {
            "The last backup by itself didn't work. “backup” says why"
        } else {
            return engine.trouble(ID, None);
        };
        engine.trouble(ID, Some(Line::toned(text, Tone::Warn)));
    }

    /// Before the user looks at something: it has to be true. Reads nothing if there is nothing to do.
    fn settle(&self, engine: &Engine, stop: &dyn Fn() -> bool) -> Result<Option<String>, String> {
        if record::needs_care(&self.place) { self.alone(engine, PATIENCE, stop)?.settled } else { Ok(None) }
    }

    // ---------- by itself ----------

    /// On the thread of the alarm. Nothing here is read or done without a schedule, and without something that has to go one day.
    fn ring(&self) {
        let config = self.config();
        let Ok(engine) = self.engine() else { return };
        let on = config.every != Every::Off && !config.folder.is_empty();
        if !on && !record::needs_care(&self.place) {
            return;
        }
        let next = match self.alone(&engine, Duration::ZERO, &|| engine.ending()) {
            Ok(mut alone) => {
                let schedule = if on { self.scheduled(&engine, &config, &mut alone.record) } else { None };
                let copy = undo::last(&self.place).map(|last| last.at.saturating_add(undo::STAYS));
                let again = alone.settled.is_err().then(|| now() + AGAIN);
                [schedule, copy, again].into_iter().flatten().min()
            }
            Err(_) => Some(now() + OTHERS),
        };
        // The settings may have changed meanwhile, and then the alarm is set already.
        if self.config() == config {
            self.wake(next);
        }
    }

    fn wake(&self, at: Option<i64>) {
        if let Some(Err(e)) = self.alarm.get().map(|a| a.set(at)) {
            complain(format!("backups can't be made by themselves: {e}"));
        }
    }

    fn scheduled(&self, engine: &Engine, config: &config::Backup, record: &mut Record) -> Option<i64> {
        let memory = *lock(&self.memory);
        let next = due(config.every, record, memory, now())?;
        if next > now() {
            return Some(next);
        }
        let at = now();
        let problem = match self.make(engine, record, config, config.log, &|| engine.ending()) {
            Ok(outcome) => {
                record.last = at;
                outcome
                    .missing
                    .iter()
                    .map(|(id, why)| format!("“{}” is missing in it: {why}", make::label(id)))
                    .collect::<Vec<_>>()
                    .join(". ")
            }
            Err(_) if engine.ending() => return None,
            Err(e) => {
                record.tried = at;
                e
            }
        };
        let told = record.told || memory.told;
        if !problem.is_empty() && !told {
            let lines = [
                (format!("A backup didn't work: {problem}"), Tone::Warn),
                ("It is tried again, and the log says this only once. The page “backup” shows how it stands.".into(), Tone::Dim),
            ];
            engine.notice(ID, lines.map(|(text, tone)| Line::toned(&text, tone)).into());
        }
        record.told = !problem.is_empty();
        record.problem = problem;
        *lock(&self.memory) = Memory { last: record.last, tried: record.tried, told: record.told };
        self.trouble(engine, record);
        if let Err(e) = record.write(&self.place) {
            complain(e);
        }
        due(config.every, record, *lock(&self.memory), now())
    }

    /// Only while holding `Turn`. The record is changed, but not written.
    fn make(
        &self,
        engine: &Engine,
        record: &mut Record,
        config: &config::Backup,
        log: bool,
        stop: &dyn Fn() -> bool,
    ) -> Result<Outcome, String> {
        let folder = full(&config.folder)?;
        // Written down before it is there, or nobody would know later that the half of a file is ours. A full disk here is no reason against a backup.
        let mut begin = |part: &Path| {
            record.parts.push(part.into());
            record.write(&self.place).unwrap_or_else(|e| complain(e));
        };
        let outcome = make::make(engine, &self.place, &folder, log, stop, &mut begin);
        make::tidy_parts(record);
        let outcome = outcome?;
        // The user has deleted an older one, and its name was free.
        record.made.retain(|m| m.path() != outcome.made.path());
        record.made.push(outcome.made.clone());
        make::tidy(record, &outcome.made, config.keep);
        Ok(outcome)
    }

    // ---------- when the user wants it ----------

    /// The lines that say what was done.
    fn now(&self, engine: &Engine, log: bool, stop: &dyn Fn() -> bool) -> Result<Vec<(String, Tone)>, String> {
        let config = self.config();
        let mut alone = self.alone(engine, PATIENCE, stop)?;
        let record = &mut alone.record;
        let outcome = self.make(engine, record, &config, log, stop).map_err(|e| format!("there is no new backup: {e}"))?;
        // It counts for the schedule when it has the same in it.
        if outcome.whole() && log == config.log {
            (record.last, record.problem, record.told) = (outcome.made.at, String::new(), false);
            *lock(&self.memory) = Memory { last: record.last, ..Memory::default() };
            self.trouble(engine, record);
        }
        let mut lines: Vec<(String, Tone)> = alone.settled.err().map(|e| (e, Tone::Error)).into_iter().collect();
        lines.push((format!("Saved {}, {}", paths::short(&outcome.made.path()), size(outcome.made.size)), Tone::Normal));
        lines.extend(
            outcome.missing.iter().map(|(id, why)| (format!("Without “{}”, which couldn't be saved: {why}", make::label(id)), Tone::Warn)),
        );
        lines.push((format!("Not in it: {}", outcome.notes.iter().fold(LEFT_OUT.to_string(), |all, n| format!("{all}. {n}"))), Tone::Dim));
        lines.push((WRITTEN.into(), Tone::Dim));
        if log {
            lines.push((format!("{TYPED}, or type “backup now without log”"), Tone::Dim));
        }
        if let Err(e) = record.write(&self.place) {
            lines.push((format!("It won't be deleted by itself later: {e}"), Tone::Warn));
        }
        Ok(lines)
    }

    fn command(&self, call: &Call, out: &Output) -> Result<(), String> {
        let engine = self.engine()?;
        if let Source::Plugin { .. } = out.source() {
            return Err("only you can do that, and no plugin".into());
        }
        let args: Vec<&str> = call.args.iter().map(String::as_str).collect();
        let press = call.activation.press;
        match args.as_slice() {
            [] | ["restore"] => {
                let half = self.settle(&engine, &|| out.stopped()).err();
                self.show(&engine, press, Say(half.map(|e| (e, Tone::Error)).into_iter().collect()))
            }
            ["now", more @ ..] => {
                let log = match more {
                    [] => self.config().log,
                    ["with", "log"] => true,
                    ["without", "log"] => false,
                    _ => return Err("type “backup now”, or “backup now without log”".into()),
                };
                if self.config().folder.is_empty() {
                    return self.ask_for_a_folder(&engine, press, true);
                }
                let wait = out.block(Block::Text(vec![Line::toned("One moment…", Tone::Dim)]));
                let done = self.now(&engine, log, &|| out.stopped());
                let lines = done.as_deref().unwrap_or_default().iter().map(|(text, tone)| Line::toned(text, *tone)).collect();
                out.set(wait, Block::Text(lines));
                done.map(drop)
            }
            [every @ ("daily" | "weekly" | "off")] | ["every", every @ ("daily" | "weekly" | "off")] => {
                engine.set_setting("backup.every", *every, By::Command(out))?;
                if *every != "off" && self.config().folder.is_empty() {
                    return self.ask_for_a_folder(&engine, press, false);
                }
                out.text(&match *every {
                    "off" => "No more backups by themselves. Those that are there stay.".into(),
                    every => format!("A backup goes to {} {every}. “backup off” ends that.", self.config().folder),
                });
                Ok(())
            }
            ["restore", one] => self.look(&engine, &full(one)?, press, &|| out.stopped()),
            // A path with spaces.
            ["restore", ..] => {
                let path = call.rest.trim().strip_prefix("restore").unwrap_or_default().trim();
                self.look(&engine, &full(path)?, press, &|| out.stopped())
            }
            ["undo"] => {
                if let Some(done) = self.undo(&engine, press, &|| out.stopped())? {
                    out.text(&sentence(&done));
                }
                Ok(())
            }
            _ => Err("“backup” knows: now, now without log, daily, weekly, off, restore <file>, undo".into()),
        }
    }

    /// The question whether to undo. A text instead, if there was something to take back right now: then an older one isn't what the user means.
    fn undo(&self, engine: &Engine, press: u64, stop: &dyn Fn() -> bool) -> Result<Option<String>, String> {
        if let Some(done) = self.settle(engine, stop)? {
            return Ok(Some(done));
        }
        let last = undo::last(&self.place).ok_or(NOTHING)?;
        self.ask(engine, |id| (page::undo(id, press, &last), Question::Undo(last)));
        Ok(None)
    }

    fn ask_for_a_folder(&self, engine: &Engine, press: u64, then_now: bool) -> Result<(), String> {
        const WHERE: &str = "Where should backups go? Choose a folder and press Save.";
        if !engine.visible() {
            return Err("where should it go? Type “backup” in the window and choose a folder".into());
        }
        self.show(engine, press, Say(vec![(WHERE.into(), Tone::Accent)]))?;
        lock(&self.pages).then_now = then_now;
        Ok(())
    }

    // ---------- the pages ----------

    /// The main page, or a new version of it.
    fn show(&self, engine: &Engine, press: u64, say: Say) -> Result<(), String> {
        let id = {
            let mut pages = lock(&self.pages);
            let id = pages.main.unwrap_or(pages.last + 1);
            (pages.last, pages.main) = (pages.last.max(id), Some(id));
            id
        };
        let config = self.config();
        let folder = full(&config.folder).ok();
        let undo = undo::last(&self.place).is_some();
        engine.page(ID, page::main(id, press, &config, &Record::read(&self.place), folder.as_deref(), undo, &say));
        Ok(())
    }

    /// There is only one question at a time.
    fn ask(&self, engine: &Engine, page: impl FnOnce(u64) -> (page::Page, Question)) {
        let mut pages = lock(&self.pages);
        pages.last += 1;
        let id = pages.last;
        let (page, question) = page(id);
        let old = pages.question.replace((id, question));
        drop(pages);
        if let Some((id, _)) = old {
            engine.close_page(ID, id);
        }
        engine.page(ID, page);
    }

    /// Unpack a file and ask what of it should come back.
    fn look(&self, engine: &Engine, path: &Path, press: u64, stop: &dyn Fn() -> bool) -> Result<(), String> {
        // What was unpacked before goes first, because both may be large.
        if let Some((id, _)) = lock(&self.pages).question.take() {
            engine.close_page(ID, id);
        }
        self.settle(engine, stop)?; // Or the page would compare with what is here by half.
        let opened = restore::open(engine, &self.place, path, stop)?;
        let last = undo::last(&self.place);
        self.ask(engine, |id| (page::question(id, press, &opened, last.as_ref()), Question::Restore(opened)));
        Ok(())
    }

    fn page_event(&self, page: u64, event: PageEvent, press: u64) {
        let Ok(engine) = self.engine() else { return };
        let (main, question) = {
            let pages = lock(&self.pages);
            (pages.main == Some(page), pages.question.as_ref().is_some_and(|q| q.0 == page))
        };
        match event {
            PageEvent::Closed => {
                let mut pages = lock(&self.pages);
                if main {
                    (pages.main, pages.then_now) = (None, false);
                }
                let old = question.then(|| pages.question.take());
                drop(pages);
                drop(old); // Its files are deleted without holding up anybody.
            }
            PageEvent::Submit { card, values } if question && card == PIECES => self.agreed(&engine, page, &values),
            PageEvent::Button(b) if question && b == "later" => engine.close_page(ID, page),
            event if main => {
                if let Err(e) = self.main_event(&engine, page, event, press) {
                    let _ = self.show(&engine, 0, Say(vec![(sentence(&e), Tone::Error)]));
                }
            }
            _ => {}
        }
    }

    fn main_event(&self, engine: &Engine, page: u64, event: PageEvent, press: u64) -> Result<(), String> {
        let wait = || engine.card(ID, page, page::busy("One moment…"));
        match event {
            PageEvent::Submit { card, values } if card == SETTINGS => {
                self.save(engine, &page::settings(&values)?)?;
                let then_now = std::mem::take(&mut lock(&self.pages).then_now);
                let say = if then_now && !self.config().folder.is_empty() {
                    wait();
                    self.now(engine, self.config().log, &|| engine.ending())?
                } else {
                    vec![("Saved.".into(), Tone::Good)]
                };
                self.show(engine, 0, Say(say))
            }
            PageEvent::Submit { card, values } if card == FILE => {
                let path = values.get(FILE).and_then(Value::as_str).unwrap_or_default().trim();
                if path.is_empty() {
                    return Err("which file? Choose one first".into());
                }
                self.look(engine, &full(path)?, press, &|| engine.ending())
            }
            PageEvent::Row { card, row, .. } if card == FILES => self.look(engine, Path::new(&row), press, &|| engine.ending()),
            PageEvent::Button(b) if b == "undo" => match self.undo(engine, press, &|| engine.ending())? {
                Some(done) => self.show(engine, 0, Say(vec![(sentence(&done), Tone::Good)])),
                None => Ok(()),
            },
            PageEvent::Button(b) if b == "now" => {
                if self.config().folder.is_empty() {
                    lock(&self.pages).then_now = true;
                    return Err("choose a folder first, and press Save".into());
                }
                wait();
                let said = self.now(engine, self.config().log, &|| engine.ending())?;
                self.show(engine, 0, Say(said))
            }
            _ => Ok(()),
        }
    }

    /// Only what is different, or everything would count as chosen by the user.
    fn save(&self, engine: &Engine, new: &config::Backup) -> Result<(), String> {
        let old = self.config();
        if !new.folder.is_empty() {
            // Only here a folder is made, where the user has just named it. The schedule never does that: the disk for it may not be there.
            let path = full(&new.folder)?;
            let made = DirBuilder::new().recursive(true).mode(0o700).create(&path);
            made.map_err(|e| format!("{}: {e}", paths::short(&path)))?;
        } else if new.every != Every::Off {
            return Err("choose a folder first".into());
        }
        let all: [(&str, Value, bool); 4] = [
            ("backup.folder", new.folder.clone().into(), new.folder != old.folder),
            ("backup.keep", new.keep.into(), new.keep != old.keep),
            ("backup.log", new.log.into(), new.log != old.log),
            ("backup.every", word(new.every).into(), new.every != old.every),
        ];
        all.into_iter().filter(|s| s.2).try_for_each(|(key, value, _)| engine.set_setting(key, value, By::Page))
    }

    /// The user has agreed to what the page asks.
    fn agreed(&self, engine: &Engine, page: u64, values: &BTreeMap<String, Value>) {
        // Taken out, so that a second press finds nothing.
        let Some((_, question)) = lock(&self.pages).question.take() else { return };
        let wanted: BTreeSet<String> = values.iter().filter(|(_, on)| **on == Value::Bool(true)).map(|(id, _)| id.clone()).collect();
        engine.card(ID, page, page::busy("One moment…"));
        let result = self.alone(engine, PATIENCE, &|| engine.ending()).and_then(|alone| {
            alone.settled.clone()?;
            match &question {
                Question::Restore(opened) => restore::restore(engine, &self.place, opened, &wanted),
                Question::Undo(seen) => undo::undo(engine, &self.place, seen),
            }
        });
        engine.close_page(ID, page);
        if result.as_ref().is_err_and(|e| e == undo::OTHER)
            && let Some(last) = undo::last(&self.place)
        {
            self.ask(engine, |id| (page::undo(id, 0, &last), Question::Undo(last)));
        }
        // Written only now, because the log may be another one since.
        const UNTIL: &str = "“backup undo” brings back how it was before, for 7 days or until you restore something again.";
        let (line, back) = match &question {
            Question::Restore(opened) => (format!("backup restore {}", paths::short(&opened.path)), UNTIL),
            Question::Undo(_) => {
                (undo::UNDO.into(), "“backup undo” once more takes that back, for 7 days or until you restore something again.")
            }
        };
        let restored = matches!(question, Question::Restore(_));
        drop(question); // With its files.
        let out = engine.entry(&line, Source::User);
        let result = result.and_then(|done| {
            if done.good.is_empty() && !done.bad.is_empty() && !done.undo {
                return Err(done.bad.join(". "));
            }
            let line = |tone| move |text: &String| Line::toned(&sentence(text), tone);
            let mut lines: Vec<Line> = done.good.iter().map(line(Tone::Normal)).chain(done.bad.iter().map(line(Tone::Error))).collect();
            // An undo that isn't finished says so itself.
            if !done.undo {
                lines.push(Line::toned("Nothing was different.", Tone::Dim));
            } else if restored || done.again.is_empty() {
                lines.push(Line::toned(back, Tone::Dim));
            }
            out.block(Block::Text(lines));
            Ok(())
        });
        engine.finish(&out, result.map_err(|e| sentence(&e)));
        self.wake(Some(now())); // It looks up when the copy has to go.
    }
}

impl Provider for Backup {
    fn id(&self) -> &str {
        ID
    }

    fn start(&self, engine: Weak<Engine>) {
        let _ = self.0.engine.set(engine.clone());
        let me = Arc::downgrade(&self.0);
        let _ = self.0.alarm.set(Alarm::new(ID, move || {
            if let Some(me) = me.upgrade() {
                me.ring();
            }
        }));
        if let Some(engine) = engine.upgrade() {
            // What was unpacked for a page that is still open.
            let me = Arc::downgrade(&self.0);
            engine.at_end(move || {
                if let Some((_, Question::Restore(opened))) = me.upgrade().and_then(|me| lock(&me.pages).question.take()) {
                    opened.leave();
                }
            });
            let place = self.0.place.clone();
            engine.on_forgotten(move |part, what| undo::forget(&place, part, what));
        }
    }

    /// Reads nothing, and looks only whether a file is there: the thread of the alarm looks up when the last one was made.
    fn configure(&self, config: &Arc<Config>) {
        let new = config.backup.clone();
        let old = lock(&self.0.config).replace(new.clone());
        if old.as_ref() == Some(&new) {
            return;
        }
        let scheduled = new.every != Every::Off && !new.folder.is_empty();
        // Without a schedule nothing is read for this. With one it has to be there right after the start: the alarm only rings later.
        if let Ok(engine) = self.0.engine() {
            let record = if scheduled { Record::read(&self.0.place) } else { Record::default() };
            self.0.trouble(&engine, &record);
        }
        let on = scheduled || record::needs_care(&self.0.place);
        self.0.wake(on.then(|| if old.is_none() { now() + self.0.after_start } else { now() }));
    }

    fn commands(&self) -> Vec<CommandInfo> {
        vec![CommandInfo {
            name: ID.into(),
            usage: "[now [without log] | daily | weekly | off | restore <file> | undo]".into(),
            about: "Settings, plugins and the log in one file, and back".into(),
        }]
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        self.0.command(call, out).map_err(|e| sentence(&e))
    }

    fn page_event(&self, page: u64, event: PageEvent, activation: &Activation) {
        self.0.page_event(page, event, activation.press);
    }
}

#[cfg(test)]
mod tests;
