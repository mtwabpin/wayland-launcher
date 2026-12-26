//! `agenda` and `cal`.
use crate::shelf::{self, Shelf};
use crate::show;
use crate::soon::ago;
use crate::sources::{self, Given, Source};
use crate::words::{self, Days};
use crate::{ID, Inner, Refresh, lock, now_ms, refused};
use jiff::ZonedDateTime;
use jiff::tz::TimeZone;
use launcher_core::{
    Action, After, Block, By, Call, Choice, CommandInfo, Engine, Icon, Item, Kind, Line, Output, Source as From, Tone, paths,
};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::channel;
use url::Url;

pub fn infos() -> Vec<CommandInfo> {
    let info = |name: &str, usage: &str, about: &str| CommandInfo { name: name.into(), usage: usage.into(), about: about.into() };
    vec![
        info(
            ID,
            "[<days> | <day> | next week | page | calendars | update | add <calendar> | remove <number>]",
            "What comes next: events, reminders and due todos. agenda 7, agenda fri, agenda page. “agenda add” takes an .ics file, a folder with \
             them, or an https address",
        ),
        info("cal", "[<month>]", "A month, with a dot at each day that has an event: cal dec, cal 2027-12"),
    ]
}

/// Lines that must never reach the disk. Whoever forgets the word “add” or writes it wrong still pastes an address, so everything counts that isn't
/// plainly harmless.
pub fn private(command: &str) -> bool {
    // Core looks behind an alias by itself, but not at the line that makes one.
    if let Some(alias) = command.trim().strip_prefix("alias ") {
        let alias = alias.replacen('=', " ", 1);
        let words: Vec<&str> = alias.split_whitespace().take(100).collect();
        return (0..words.len()).any(|at| matches!(words[at], "agenda" | "cal") && private(&words[at..].join(" ")));
    }
    let mut words = command.split_whitespace();
    if !matches!(words.next(), Some("agenda" | "cal")) {
        return false;
    }
    let rest: Vec<&str> = words.collect();
    let path = |w: &str| w.trim_start_matches(['"', '\'']).starts_with(['/', '~']) || w.to_ascii_lowercase().starts_with("file:");
    match rest[..] {
        ["add", first, ..] => !path(first) || rest.iter().any(|w| w.contains("://") && !w.to_ascii_lowercase().starts_with("file:")),
        _ => rest.iter().any(|w| w.contains([':', '@', '?', '=']) || w.len() > 40 || (w.contains('/') && w.contains(char::is_alphabetic))),
    }
}

impl Inner {
    pub fn run(self: &Arc<Self>, call: &Call, out: &Output) -> Result<(), String> {
        let engine = self.engine().ok_or("the launcher is about to end")?;
        let now = ZonedDateTime::now();
        let rest = call.rest.trim();
        if call.name == "cal" {
            let first = words::month(rest, now.date())?;
            return self.shown(out, &engine, || self.month(&engine, first));
        }
        self.sources.sweep();
        let (word, after) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        match word {
            "add" if !after.trim().is_empty() => self.add(&engine, after, call.activation.press, out),
            "add" | "calendars" => self.about(out),
            "remove" => self.remove(&engine, after.trim(), call.activation.press, out),
            "page" => self.open_page(&call.activation),
            _ => {
                let update = rest == "update";
                let usual = self.days.load(Ordering::Relaxed);
                let days = Days::read(if update { "" } else { rest }, now.date(), usual)?;
                if update {
                    // Nobody but the user may open the question for the password, or ask a server more often than once an hour.
                    let user = out.source() == From::User;
                    if user && self.unlock(&engine, call.activation.press).is_none() {
                        return Err("the keyring is still locked, so nothing has changed".into());
                    }
                    self.ask(if user { Refresh::Now } else { Refresh::Old }, out);
                }
                self.shown(out, &engine, || self.list(&engine, days))
            }
        }
    }

    /// Show this at once, and again when something new has come from the web.
    fn shown(self: &Arc<Self>, out: &Output, engine: &Engine, blocks: impl Fn() -> Vec<Block>) -> Result<(), String> {
        let mut numbers = vec![];
        let mut put = |new: Vec<Block>| {
            let empty = || Block::Text(vec![]);
            let most = new.len().max(numbers.len());
            for (n, block) in new.into_iter().chain(std::iter::repeat_with(empty)).take(most).enumerate() {
                match numbers.get(n) {
                    Some(number) => out.set(*number, block),
                    None => numbers.push(out.block(block)),
                }
            }
        };
        let before = blocks();
        put(before.clone());
        // Nobody waits for the web while the launcher ends.
        let closed = self.sources.closed();
        if !engine.ending() && (self.ask(Refresh::Old, out) || self.sources.closed() != closed) {
            let after = blocks();
            if after != before && !out.stopped() {
                put(after);
            }
        }
        Ok(())
    }

    /// Ask the web and wait until that is over, or the user has had enough. False when there was nothing to ask.
    fn ask(self: &Arc<Self>, what: Refresh, out: &Output) -> bool {
        let (done, wait) = channel();
        let stop = done.clone();
        if !self.refresh(what, Some(done)) {
            return false;
        }
        out.on_stop(move || {
            let _ = stop.send(());
        });
        let _ = wait.recv();
        true
    }

    /// The list for the log.
    fn list(&self, engine: &Engine, range: Days) -> Vec<Block> {
        let now = ZonedDateTime::now();
        let (zone, today) = (now.time_zone(), now.date());
        let all = engine.due(show::starts(range.first, zone), show::starts(range.end(), zone));
        let days = show::days(&all, range, &now);
        let calendars = self.calendars();
        let mut out = vec![];
        for day in &days {
            let mut heading = Line::plain(&day.title(today));
            heading.0.iter_mut().for_each(|s| s.bold = true);
            out.push(Block::Text(vec![heading]));
            let item = |row: &show::Row| {
                show::item(
                    row,
                    format!("{}  {}", row.when, row.due.title),
                    show::about(row, &now, calendars),
                    format!("{} {}", day.date, row.due.id),
                )
            };
            out.push(Block::List(day.rows.iter().map(item).collect()));
        }
        let mut lines = vec![];
        if days.is_empty() {
            let last = range.end().yesterday().unwrap_or(range.first);
            lines.push(Line::plain(&match range.count {
                1 => format!("Nothing on {}", show::heading(range.first, today)),
                _ => format!("Nothing from {} to {}", show::date(range.first, today), show::date(last, today)),
            }));
        }
        lines.extend(self.notes());
        if !lines.is_empty() {
            out.push(Block::Text(lines));
        }
        out
    }

    fn month(&self, engine: &Engine, first: jiff::civil::Date) -> Vec<Block> {
        let now = ZonedDateTime::now();
        let (zone, last) = (now.time_zone(), first.last_of_month());
        let all = engine.due(show::starts(first, zone), show::starts(last.tomorrow().unwrap_or(last), zone));
        let busy = show::busy(&all, zone, first, last);
        let mut out = vec![Block::Output(show::month(first, now.date(), &busy, show::week_start(&show::locale())))];
        // A day without a dot may have something after all.
        let problems = self.problems();
        if !problems.is_empty() {
            out.push(Block::Text(few(&problems, "")));
        }
        out
    }

    /// Which calendars aren't there, or not in full.
    fn problems(&self) -> Vec<String> {
        let mut problems = self.sources.all().1;
        if let Some(shelf) = lock(&self.shelf).as_ref() {
            problems.extend(shelf.calendars.iter().flat_map(|c| c.problems.iter().cloned()));
        }
        problems.extend(lock(&self.state).missing.iter().cloned());
        problems
    }

    /// How many calendars there are, if somebody has just looked.
    pub fn calendars(&self) -> usize {
        lock(&self.shelf).as_ref().map_or(0, |s| s.calendars.len())
    }

    /// What the user should know about the calendars: which are missing, broken or old.
    pub fn notes(&self) -> Vec<Line> {
        let dim = |text: &str| Line::toned(text, Tone::Dim);
        let warn = |text: &str| Line::toned(&launcher_core::sentence(text), Tone::Warn);
        let (sources, problems) = (self.sources.all().0, self.problems());
        if sources.is_empty() && problems.is_empty() {
            return vec![dim("There is no calendar yet. “agenda add” takes an .ics file, a folder with them, or an https address")];
        }
        let now = now_ms();
        let mut out = few(&problems, "");
        let closed = self.sources.closed();
        for source in &sources {
            let Some(host) = source.host() else { continue };
            let copy = self.copy(&mut lock(&self.state), &source.id);
            let age =
                if copy.fresh > 0 { format!("What is here is from {}", ago(copy.fresh, now)) } else { "Its events are missing".into() };
            if !copy.problem.is_empty() {
                out.push(warn(&format!("{}. {age}", copy.problem)));
            } else if let Some(why) = closed.as_ref().filter(|_| copy.old(now) && self.sources.needs(source)) {
                out.push(warn(&format!("{host}: {why}. {age}. “agenda update” tries the keyring again")));
            } else if copy.fresh == 0 {
                out.push(dim(&format!("Asking {host} …")));
            }
        }
        out
    }

    /// Which calendars there are.
    fn about(&self, out: &Output) -> Result<(), String> {
        let shelf = self.shelf();
        let (sources, problems) = self.sources.all();
        let dim = |text: &str| Line::toned(text, Tone::Dim);
        let mut lines: Vec<Line> = problems.iter().map(|p| Line::toned(p, Tone::Warn)).collect();
        for (n, source) in sources.iter().enumerate() {
            let own: Vec<_> = shelf.calendars.iter().filter(|c| c.source == source.id).collect();
            let events = own.iter().map(|c| c.events()).sum();
            let names: Vec<String> = own.iter().map(|c| c.name.to_string()).filter(|name| *name != source.shown()).take(5).collect();
            let mut about = vec![source.shown(), shelf::count(events, "event")];
            if source.settings && source.host().is_some() {
                about.push(format!("from {}", launcher_core::settings::FILE));
            }
            if source.open {
                about.push("its address is in a file, not in a keyring".into());
            }
            if source.host().is_some() {
                let copy = self.copy(&mut lock(&self.state), &source.id);
                about.push(if copy.fresh > 0 { format!("asked {}", ago(copy.fresh, now_ms())) } else { "never reached".into() });
            }
            let name = if names.is_empty() { String::new() } else { format!("{}  ", names.join(", ")) };
            let mut line = Line::plain(&format!("{}  {name}", n + 1));
            line.0.extend(dim(&about.join(" · ")).0);
            lines.push(line);
            lines.extend(few(&own.iter().flat_map(|c| c.problems.clone()).collect::<Vec<_>>(), "    "));
        }
        if sources.is_empty() {
            lines.push(Line::plain("There is no calendar yet"));
        } else {
            lines.push(dim("“agenda remove 1” takes the first one away. The file, folder or website itself stays as it is"));
        }
        lines.extend(
            [
                "Add one with “agenda add ~/calendars” (a file, or a folder as vdirsyncer writes it) or “agenda add https://…”",
                "Google, Outlook, iCloud and Nextcloud call that a secret, published or public address. Whoever has it can read the calendar, so \
                 it doesn't go into the log, the history or the backup",
            ]
            .map(dim),
        );
        out.block(Block::Text(lines));
        Ok(())
    }

    fn add(self: &Arc<Self>, engine: &Arc<Engine>, text: &str, press: u64, out: &Output) -> Result<(), String> {
        // Where a plugin says it: what the user reads as their calendar is their own decision.
        if out.source() != From::User {
            return Err("only you can add a calendar, not a plugin or a timer".into());
        }
        let url = match sources::given(text)? {
            Given::Disk(path) => return self.add_file(engine, path, out),
            Given::Web(url) => url,
        };
        // The line with the key goes off the screen, and what follows stands under a line that only has the host.
        out.forget();
        self.add_web(engine, url, press, false);
        Ok(())
    }

    /// Enter on "Keep it in this file".
    pub fn keep(self: &Arc<Self>, number: i64, press: u64) -> Result<After, String> {
        let engine = self.engine().ok_or("the launcher is about to end")?;
        let waits = lock(&self.state).pending.take_if(|p| p.0 == number);
        let (_, url) = waits.ok_or("this address isn't here any more. Give it again with “agenda add”")?;
        self.add_web(&engine, url, press, true);
        Ok(After::Stay)
    }

    /// `in_file`: the user has read that there is no keyring, and wants the address in a file.
    fn add_web(self: &Arc<Self>, engine: &Arc<Engine>, url: Url, press: u64, in_file: bool) {
        let out = engine.private_entry(&format!("agenda add {}", url.domain().unwrap_or_default()), From::User);
        let (added, shown) = engine.with_keyring(&*self.sources.secrets, sources::OWNER, press, || self.sources.add(&url, in_file));
        if shown.is_none() {
            refused(engine);
        }
        let result = added.map(|source| {
            let Some(source) = source else { return self.ask_for_file(url, &out) };
            lock(&self.state).copies.remove(&source.id);
            // If somebody else is asking just now, this one is left for a second round.
            for _ in 0..2 {
                if self.copy(&mut lock(&self.state), &source.id).next == 0 {
                    self.ask(Refresh::One(source.id.clone()), &out);
                }
            }
            self.shelf();
            self.changed();
            out.block(Block::Text(self.added(&source)));
        });
        engine.finish(&out, result);
    }

    /// Nothing is kept yet. The address waits in memory, and neither the log nor the row knows it.
    fn ask_for_file(&self, url: Url, out: &Output) {
        let file = paths::short(&self.sources.file());
        let text = "There is no keyring here, so nothing is saved yet. Whoever has this address can read the calendar. In a file only you can read \
                    it, but so can every program that you start, and it is in each copy of your home folder";
        out.block(Block::Text(vec![Line::toned(text, Tone::Warn)]));
        let number = now_ms();
        lock(&self.state).pending = Some((number, url));
        out.block(Block::List(vec![Item {
            id: "keep".into(),
            title: "Keep the address in a file".into(),
            subtitle: file,
            icon: Icon::Builtin("file".into()),
            kind: Kind::Command,
            matched: vec![],
            score: 0,
            action: Action::Activate(json!({ "keep": number })),
            more: vec![],
            choice: Choice::Careful,
            provider: ID.into(),
        }]));
    }

    /// A file or a folder goes into the settings, when there is something in it.
    fn add_file(self: &Arc<Self>, engine: &Engine, path: PathBuf, out: &Output) -> Result<(), String> {
        let source = Source::disk(path.clone());
        if self.sources.all().0.iter().any(|s| s.id == source.id) {
            return Err("this calendar is there already".into());
        }
        // Before the long part, whether it can be added at all.
        self.sources.list(Some(&path), None)?;
        let found = Shelf::load(std::slice::from_ref(&source), &self.sources.folder, &TimeZone::system(), None);
        // A folder that is still empty is fine: whoever fills it may come later. A name with a mistake isn't.
        if found.calendars.iter().all(|c| c.events() == 0) && !path.is_dir() {
            let why = found.calendars.iter().flat_map(|c| &c.problems).next().cloned();
            return Err(why.unwrap_or_else(|| "there are no events in it".into()));
        }
        let one = lock(&self.sources.edit);
        // Another one may have come while this one was being read.
        if self.sources.all().0.iter().any(|s| s.id == source.id) {
            return Err("this calendar is there already".into());
        }
        engine.set_setting("calendar.sources", self.sources.list(Some(&path), None)?, By::Command(out))?;
        drop(one);
        self.changed();
        out.block(Block::Text(self.added(&source)));
        Ok(())
    }

    /// What there is to say about a calendar that has just come.
    fn added(&self, source: &Source) -> Vec<Line> {
        let shelf = self.shelf();
        let own: Vec<_> = shelf.calendars.iter().filter(|c| c.source == source.id).collect();
        let events = own.iter().map(|c| c.events()).sum();
        let names: Vec<String> = own.iter().map(|c| c.name.to_string()).take(5).collect();
        let number = self.sources.all().0.iter().position(|s| s.id == source.id).map_or(0, |n| n + 1);
        let mut out = vec![Line::plain(&format!(
            "Added {} with {}. “agenda remove {number}” takes it away",
            if names.is_empty() { source.shown() } else { names.join(", ") },
            shelf::count(events, "event")
        ))];
        let copy = self.copy(&mut lock(&self.state), &source.id);
        let problems = own.iter().flat_map(|c| &c.problems).chain(Some(&copy.problem).filter(|p| !p.is_empty()));
        out.extend(problems.map(|p| Line::toned(&launcher_core::sentence(p), Tone::Warn)));
        if source.open {
            let file = paths::short(&self.sources.file());
            out.push(Line::toned(&format!("Its address is in {file}. Only you can read that file"), Tone::Warn));
        }
        out
    }

    fn remove(self: &Arc<Self>, engine: &Engine, text: &str, press: u64, out: &Output) -> Result<(), String> {
        if text.is_empty() {
            return self.about(out);
        }
        if out.source() != From::User {
            return Err("only you can take a calendar away, not a plugin or a timer".into());
        }
        let (all, _) = self.sources.all();
        let number = text.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).filter(|n| *n < all.len());
        let source = match number {
            Some(n) => &all[n],
            None => {
                let shelf = self.shelf();
                let named = |s: &&Source| {
                    let same = |name: &str| name.eq_ignore_ascii_case(text);
                    same(&s.shown()) || shelf.calendars.iter().any(|c| c.source == s.id && same(&c.name))
                };
                let mut found = all.iter().filter(named);
                match (found.next(), found.next()) {
                    (Some(one), None) => one,
                    (Some(_), Some(_)) => return Err("several calendars are called that. “agenda calendars” shows their numbers".into()),
                    _ => return Err("there is no such calendar. “agenda calendars” shows all with their numbers".into()),
                }
            }
        };
        if source.settings {
            let _one = lock(&self.sources.edit);
            engine.set_setting("calendar.sources", self.sources.list(None, Some(source))?, By::Command(out))?;
        } else if source.open {
            self.sources.remove(source)?;
        } else {
            // Some keyrings ask before they remove anything.
            let (gone, shown) = engine.out_of_keyring(&*self.sources.secrets, sources::OWNER, press, || self.sources.remove(source));
            if shown.is_none() {
                refused(engine);
            }
            gone?;
        }
        lock(&self.state).copies.remove(&source.id);
        self.changed();
        let what = if source.host().is_some() { "Its copy here is deleted" } else { "The files stay where they are" };
        out.text(&format!("{} isn't in the agenda any more. {what}", source.shown()));
        Ok(())
    }
}

/// Problems as lines, but not hundreds of them.
fn few(problems: &[String], before: &str) -> Vec<Line> {
    const MOST: usize = 10;
    let warn = |text: &str| Line::toned(&format!("{before}{}", launcher_core::sentence(text)), Tone::Warn);
    let mut out: Vec<Line> = problems.iter().take(MOST).map(|p| warn(p)).collect();
    if problems.len() > MOST {
        out.push(warn(&format!("and {} more like that", problems.len() - MOST)));
    }
    out
}
