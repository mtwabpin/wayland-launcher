//! What a plugin does outside of its log entries and pages: the line above the log, numbers for shaders, dates for `agenda`, and a few commands
//! of the launcher.
use crate::api::{allowed, once_more};
use crate::db::{Date, WORDS};
use crate::host::{Host, Plugin};
use crate::manifest::{is_word, time_of_day};
use crate::run::Run;
use crate::values::{self, Args, any_text, object, plain, tone};
use crate::{ID, time};
use launcher_core::entry::clean;
use launcher_core::{Due, DueKind, Engine, Line, Source, Tone};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Changes of the line above the log, of numbers, and of planned runs, that one event may make.
pub const CHANGES: usize = 200;
const NUMBERS: usize = 20;
/// Commands of the launcher that one event may start.
const COMMANDS: usize = 10;
/// So long after the user did something, `run` still works. They have to see what their command did, and not wonder later why the music plays.
const SOON: Duration = Duration::from_secs(10);
const DAY: i64 = 86_400_000;

/// What each plugin shows now, so that it can be taken away with the plugin.
#[derive(Default)]
pub struct Shown(Mutex<Everything>);

#[derive(Default)]
struct Everything {
    /// By id.
    plugins: BTreeMap<String, Things>,
    /// What the engine knows of their numbers, by the names for shaders.
    given: BTreeMap<String, f32>,
}

#[derive(Default)]
struct Things {
    line: bool,
    numbers: BTreeMap<String, f32>,
    /// The name in Kolahal, for one that has to have another one here.
    there: Option<String>,
}

impl Everything {
    /// All numbers under the names that shaders follow. One made for Kolahal follows “weather.rain”, also where that plugin has to be “k-weather”. But no
    /// plugin changes a number of another one: while the plugin that really is “weather” gives its own, that of “k-weather” is “k-weather.rain”.
    fn numbers(&self) -> BTreeMap<String, f32> {
        let mut all = BTreeMap::new();
        for (id, things) in &self.plugins {
            for (name, value) in &things.numbers {
                let free = |there: &&str| self.plugins.get(*there).is_none_or(|owner| !owner.numbers.contains_key(name));
                let plugin = things.there.as_deref().filter(free).unwrap_or(id);
                all.insert(format!("{plugin}.{name}"), *value);
            }
        }
        all
    }
    /// After any change. One of them can move the number of another plugin.
    fn tell(&mut self, engine: &Engine) {
        let now = self.numbers();
        self.given.keys().filter(|name| !now.contains_key(*name)).for_each(|name| engine.give(name, None));
        now.iter().filter(|(name, value)| self.given.get(*name) != Some(value)).for_each(|(name, value)| engine.give(name, Some(*value)));
        self.given = now;
    }
}

impl Host {
    /// Show something of this plugin until `take_back`. Both use the same lock, and the plugin has lost its rights before that one is called: so either
    /// this sees it, or that one takes away what was shown here.
    fn show(&self, plugin: &Plugin, change: impl FnOnce(&Arc<Engine>, &mut Things) -> Result<(), String>) -> Result<(), String> {
        let mut all = launcher_core::lock(&self.shown.0);
        if !self.current(plugin) {
            return Err(format!("{} isn't there any more", plugin.name()));
        }
        plugin.ready()?;
        let engine = self.engine().upgrade().ok_or("the launcher is ending")?;
        change(&engine, all.plugins.entry(plugin.id.clone()).or_default())?;
        all.tell(&engine);
        Ok(())
    }
    /// The plugin is gone, switched off or paused.
    pub fn take_back(&self, id: &str) {
        let mut all = launcher_core::lock(&self.shown.0);
        let (Some(things), Some(engine)) = (all.plugins.remove(id), self.engine().upgrade()) else { return };
        if things.line {
            engine.status(ID, id, None);
        }
        all.tell(&engine);
    }
}

pub fn call(run: &mut Run, a: &Args) -> Result<Value, String> {
    match a.name {
        "status" => status(run, a),
        "give" => give(run, a),
        "run" => command(run, a),
        "agenda.set" => agenda(run, a),
        _ => {
            let id = a.text(0, "id")?;
            run.host.keep(&run.plugin, true, |db| db.remove_date(&run.plugin.id, &id)).map(Value::from)
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct StatusOptions {
    tone: Option<Value>,
    run: Option<Value>,
}

/// One line for each plugin, with its name in front, so that it can't speak for somebody else.
fn status(run: &mut Run, a: &Args) -> Result<Value, String> {
    once_more(&mut run.used.changes, CHANGES, "changes")?;
    let o: StatusOptions = a.options(1)?;
    let line = match a.get(0) {
        None => None,
        Some(_) => {
            let text: String = clean(&a.text(0, "text")?).chars().take(120).collect();
            let mut line = Line::toned(&format!("{}: ", run.plugin.name()), Tone::Dim);
            line.0.extend(Line::toned(&text, tone(o.tone.as_ref())?).0);
            let words = o.run.map(|r| values::words(&r)).transpose().map_err(|e| format!("status: {e}"))?;
            Some((line, words.map(|w| values::start(&run.plugin, &w, run.private))))
        }
    };
    run.host.show(&run.plugin, |engine, things| {
        things.line = line.is_some();
        engine.status(ID, &run.plugin.id, line);
        Ok(())
    })?;
    Ok(Value::Null)
}

fn give(run: &mut Run, a: &Args) -> Result<Value, String> {
    once_more(&mut run.used.changes, CHANGES, "changes")?;
    let name = a.text(0, "name")?;
    if !is_word(&name) {
        return Err(format!("give: “{}” may only have small letters, digits and -", clean(&name)));
    }
    let value = match a.get(1) {
        None => None,
        Some(_) => Some(a.number(1, "value")? as f32).filter(|v| v.is_finite()),
    };
    let id = &run.plugin.id;
    let of_kolahal = run.plugin.manifest.as_ref().is_some_and(|m| m.kolahal.is_some());
    let there = Some(crate::kolahal::name_there(id)).filter(|there| of_kolahal && there != id).map(String::from);
    run.host.show(&run.plugin, |_, things| {
        things.there = there;
        match value {
            Some(_) if things.numbers.len() >= NUMBERS && !things.numbers.contains_key(&name) => {
                return Err(format!("give: a plugin can have {NUMBERS} numbers at most"));
            }
            Some(value) => things.numbers.insert(name, value),
            None => things.numbers.remove(&name),
        };
        Ok(())
    })?;
    Ok(Value::Null)
}

/// What `run` may start, and whether something may stand behind it. Only what does no harm, whoever wants it and with whatever words. Not here on
/// purpose: all that runs a program or opens an app or an address (a plugin that writes files could have written what is opened, and an address can
/// carry anything out), moves the keyboard to another window while the user goes on typing, answers a question, changes settings, deletes, shows a text without saying whose it is, or deals with what is private. A
/// new command isn't here either until somebody thinks about it.
const HARMLESS: &[(&str, bool)] = &[
    ("volume", true),
    ("output", true),
    ("brightness", true),
    ("playing", true),
    ("play", true),
    ("pause", true),
    ("skip", true),
    ("previous", true),
    ("stopwatch", false),
    ("windows", true),
    ("battery", false),
    ("apps", true),
    ("calc", true),
    ("convert", true),
    ("date", true),
    ("time", true),
    ("help", true),
];

/// The first word of a line that a plugin may run.
fn harmless(line: &str) -> Result<&str, String> {
    let no = |why: &str| Err(format!("not allowed: {why}"));
    if line.chars().count() > 200 || line.chars().any(|c| c.is_control() || (c.is_whitespace() && c != ' ')) {
        return no("a line for run is short and has no tabs or line breaks");
    }
    // Also inside quotes. Then nobody has to be sure that two readers of the line understand the quotes in the same way.
    if line.contains(['|', '&', '$', '`', ';', '\\']) {
        return no("run starts one command, without | & $ ` ; or \\");
    }
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    match HARMLESS.iter().find(|(name, _)| *name == word) {
        Some((_, false)) if !rest.trim().is_empty() => no(&format!("nothing can stand behind “{word}” here")),
        Some(_) => Ok(word),
        None => {
            let names: Vec<&str> = HARMLESS.iter().map(|(n, _)| *n).collect();
            no(&format!("“{}” can't be started by a plugin. There are: {}", clean(word), names.join(", ")))
        }
    }
}

fn soon() -> Duration {
    #[cfg(feature = "testing")]
    if let Some(time) = *crate::testing::SOON.lock().unwrap() {
        return time;
    }
    SOON
}

fn command(run: &mut Run, a: &Args) -> Result<Value, String> {
    allowed(run, "commands")?;
    match run.user {
        None => return Err("not allowed: run is only for right after the user did something: a command, a result, or a page".into()),
        Some(at) if at.elapsed() > soon() => {
            return Err(format!("not allowed: run is only for the {} seconds after the user did something", SOON.as_secs()));
        }
        Some(_) => {}
    }
    once_more(&mut run.used.commands, COMMANDS, "commands")?;
    let line = a.text(0, "line")?;
    let line = line.trim_matches(' ');
    let word = harmless(line)?;
    let engine = run.host.engine().upgrade().ok_or("the launcher is ending")?;
    // The user can call something else by this name. An alias stands for any line, also for one in the shell.
    if engine.config().aliases.contains_key(word) || run.host.by_command(word).is_some() {
        return Err(format!("not allowed: here “{word}” is an alias or a command of a plugin"));
    }
    if engine.secret(line) {
        return Err("not allowed: this command is private".into());
    }
    // The space in front keeps it off the disk, like what the user typed for this.
    let line = if run.private { format!(" {line}") } else { line.into() };
    let source = Source::Plugin { id: run.plugin.id.clone(), why: "it started this".into() };
    run.host.permitted(&run.plugin, "commands")?;
    run.host.show(&run.plugin, |engine, _| engine.submit_from(&line, source).map(drop).ok_or_else(|| "run: the line is empty".into()))?;
    Ok(true.into())
}

// ---------- dates ----------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DateIn {
    #[serde(default, deserialize_with = "any_text")]
    id: String,
    #[serde(deserialize_with = "any_text")]
    title: String,
    day: String,
    #[serde(default, deserialize_with = "any_text")]
    at: String,
    #[serde(default, deserialize_with = "any_text")]
    note: String,
    /// "event" or "todo".
    #[serde(default, deserialize_with = "any_text")]
    kind: String,
    run: Option<Value>,
}

fn date(v: &Value, id: Option<String>) -> Result<Date, String> {
    let d: DateIn = object(v)?;
    let todo = match d.kind.as_str() {
        "" | "event" => false,
        "todo" => true,
        other => return Err(format!("a date is an “event” or a “todo”, not “{}”", cut(other, 40))),
    };
    let run = d.run.map(|r| values::words(&r)).transpose()?.unwrap_or_default();
    checked(Date { id: id.unwrap_or(d.id), title: d.title, day: d.day, at: d.at, note: d.note, todo, run })
}

fn cut(text: &str, most: usize) -> String {
    clean(text).chars().take(most).collect()
}

/// A date as a plugin may keep it. Also for one out of a backup, which anybody can have written.
pub fn checked(d: Date) -> Result<Date, String> {
    if d.id.is_empty() || d.id.len() > 200 {
        return Err("each date needs an id, 200 bytes at most".into());
    }
    if !time::is_day(&d.day) {
        return Err(format!("“{}” isn't a day. Write “2026-12-24”", cut(&d.day, 40)));
    }
    if !d.at.is_empty() && time_of_day(&d.at).is_none() {
        return Err(format!("“{}” isn't a time. Write “18:30”, or leave it out for the whole day", cut(&d.at, 40)));
    }
    if d.run.len() > WORDS || d.run.iter().map(String::len).sum::<usize>() > 1000 {
        return Err("run is too long".into());
    }
    let run = d.run.iter().map(|word| clean(word)).collect();
    Ok(Date { title: cut(&d.title, 200), note: cut(&d.note, 500), run, ..d })
}

/// `agenda.set(id, { … })`, or a list of them, each with its id.
fn agenda(run: &mut Run, a: &Args) -> Result<Value, String> {
    let wrong = |e: String| format!("agenda.set: {e}");
    let dates = match a.get(0) {
        Some(Value::Array(all)) => {
            let one = |(i, v): (usize, &Value)| date(v, None).map_err(|e| format!("agenda.set: number {}: {e}", i + 1));
            all.iter().enumerate().map(one).collect::<Result<Vec<_>, _>>()?
        }
        // An empty list in Lua.
        Some(Value::Object(o)) if o.is_empty() => vec![],
        id => {
            let id = id.and_then(plain).ok_or_else(|| wrong("the id must be text".into()))?;
            vec![date(a.get(1).unwrap_or(&Value::Null), Some(id)).map_err(wrong)?]
        }
    };
    if !dates.is_empty() {
        run.host.keep(&run.plugin, true, |db| db.set_dates(&run.plugin.id, &dates))?;
    }
    Ok(Value::Null)
}

/// What the plugins have between these two times, for `agenda`. None of them runs for this.
pub fn due(host: &Arc<Host>, from: i64, to: i64) -> Vec<Due> {
    let (Some(first), Some(last)) = (time::day_of(from), time::day_of(to)) else { return vec![] };
    let now = (time::now() * 1000.0) as i64;
    let mut all = vec![];
    for p in host.plugins() {
        if host.look(&p).is_err() || p.ready().is_err() {
            continue;
        }
        let dates = host.keep(&p, false, |db| db.dates(&p.id, &first, &last)).unwrap_or_default();
        all.extend(dates.into_iter().filter_map(|d| {
            let start = time::day_start(&d.day)?;
            let whole_day = d.at.is_empty();
            let at = if whole_day { start } else { time::moment(&d.day, &d.at)? };
            let overdue = d.todo && at < from && (from..=to).contains(&now);
            if !overdue && (at > to || if whole_day { at + DAY <= from } else { at < from }) {
                return None;
            }
            Some(Due {
                id: format!("plugin:{}:{}", p.id, clean(&d.id)),
                title: d.title,
                kind: if d.todo { DueKind::Todo } else { DueKind::Event },
                from: at,
                to: None,
                whole_day,
                note: d.note,
                source: p.name().into(),
                provider: String::new(),
                action: (!d.run.is_empty()).then(|| values::start(&p, &d.run, false)),
            })
        }));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_plugin_may_run() {
        for good in ["volume 30", "volume +5", "pause", "time tokyo", "calc 2 * (3 + 4)", "stopwatch", "stopwatch ", "help “volume”"] {
            assert!(harmless(good).is_ok(), "{good}: {:?}", harmless(good));
        }
        for bad in [
            "", "focus Mail", "workspace 2", " volume 30", "$ ls", "$ls", "volume 30 && $ ls", "volume 30&&config", "volume 30 | $ cat",
            "volume \"|\"", "calc `ls`", "calc $(ls)", "volume\t30", "volume\u{a0}30", "volume\n$ ls", "volume 30\r$ ls", "Volume 30",
            "vol", "plugin allow x exec", "plugin", "exec", "config", "config reload", "settings", "alias x = $ ls", "undo", "theme dark",
            "backup", "codes", "ask x", "notifs", "mute", "unmute", "usage", "speak hi", "lock", "suspend", "logout", "reboot", "poweroff",
            "profile fast", "open kitty", "open https://example.org/?all", "web x", "clear", "history", "history clear", "clipboard",
            "wifi off", "vpn x", "bluetooth off", "close Mail", "mic mute", "input x", "find x", "wallpaper x", "shader x", "remind me",
            "storage", "storage ~", "info firefox", "data", "installs", "fetch", "timer 5", "stopwatch Your password is needed",
            "battery x", "volume;ls", "calc \\", "18 * 2", "\u{200b}volume 3",
        ] {
            assert!(harmless(bad).is_err(), "{bad}");
        }
        assert!(harmless(&format!("calc {}", "1".repeat(300))).is_err());
    }
}
