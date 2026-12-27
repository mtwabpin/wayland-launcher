//! The launcher's own part of a backup: settings, aliases, themes, the log and the history. Saving leaves out what may be a secret. Restoring takes
//! nothing for granted, and switches nothing on that the user hasn't agreed to.
//!
//! In the folder: `settings.json` with every setting and alias as it counts now, `themes/`, the two files of `log.rs`, and `config.toml` for the
//! user to read. That one never comes back by itself, because the launcher never writes there.
use super::undo::{self, Keep, Wanted};
use super::{amount, has_key, listing, log, read, write};
use crate::secrets::holds_key;
use crate::settings::{self, Changed, Choice, New, Settings, keys};
use crate::theme::{Around, LIGHT, Theme, following};
use crate::{Engine, Event, Found, paths};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::{Arc, atomic::Ordering};

const SETTINGS: &str = "settings.json";
const THEMES: &str = "themes";
/// For `backup undo`: `Changed`, and which parts of the log were replaced.
const CHANGED: &str = "changed.json";
const REPLACED: &str = "replaced.json";

/// The largest file of settings, the largest theme, and how many of these and of aliases there may be.
const LARGEST: u64 = 1 << 20;
const THEME: u64 = 64 << 10;
const MANY: usize = 1000;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    settings: BTreeMap<String, Value>,
    aliases: BTreeMap<String, String>,
}

// ---------- secrets ----------

/// The strings in a TOML file without their quotes (true), the comments, and what is between them, as places in the text. The file has to be one that
/// can be read.
fn pieces(text: &str) -> Vec<(std::ops::Range<usize>, bool)> {
    let (mut all, mut at) = (vec![], 0);
    while let Some(first) = text[at..].chars().next() {
        if let Some(quote) = ["\"\"\"", "'''", "\"", "'"].into_iter().find(|q| text[at..].starts_with(q)) {
            let start = at + quote.len();
            let mut escaped = false;
            let end = text[start..].char_indices().find(|(i, c)| {
                let ends = !escaped && text[start + i..].starts_with(quote);
                escaped = !escaped && *c == '\\' && first == '"';
                ends
            });
            let mut end = end.map_or(text.len(), |(i, _)| start + i);
            // One or two quotes may stand directly before the three that end it.
            while quote.len() == 3 && end < text.len() && text[end + 1..].starts_with(quote) {
                end += 1;
            }
            all.push((start..end, true));
            at = (end + quote.len()).min(text.len());
        } else {
            let ends = |c: char| c == '\n' || first != '#' && "\"'#".contains(c);
            let after = at + first.len_utf8();
            let end = text[after..].find(ends).map_or(text.len(), |i| after + i);
            all.push((at..end, false));
            at = end;
        }
    }
    all
}

/// An address that may have a key in it: a name and password, a word for it, or a long run of letters and digits as no name has.
fn keyish(address: &str) -> bool {
    let rest = address.split_once("://").map_or(address, |a| a.1);
    has_key(address)
        || rest
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
            .any(|run| run.len() >= 20 && run.contains(|c: char| c.is_ascii_digit()) && run.contains(|c: char| c.is_ascii_alphabetic()))
}

/// What addresses of calendars often have in them, and other lines too.
const WORDS: [&str; 4] = ["calendar", "calendars", "basic.ics", "remote.php"];

/// `config.toml` without the addresses in it, but for these. Also comments have some: an old calendar that is switched off, for example. An address may
/// have any character in it, so it goes with everything after it in the same string or comment.
/// None: something of a calendar is still there, written in a way that this doesn't know. Or nobody can tell what belongs to an address.
fn scrub(text: &str, but: &[&str], calendars: &[String]) -> Option<String> {
    let (mut out, mut at) = (String::new(), 0);
    if text.contains("://") {
        toml::from_str::<toml::Table>(text).ok()?;
        for (range, string) in pieces(text) {
            let piece = &text[range.clone()];
            let Some(address) = piece.find("://").filter(|_| !(string && but.contains(&piece))) else { continue };
            out += &text[at..range.start];
            out += piece[..address].trim_end_matches(|c: char| c.is_ascii_alphanumeric() || "+.-".contains(c));
            out += "(left out)";
            at = range.end;
        }
    }
    out += &text[at..];
    // Who asks, whole pieces of the path, and what these are made of.
    let parts = calendars.iter().filter(|c| c.contains("://")).flat_map(|c| {
        let mut parts = c.split('/');
        let who = parts.nth(2).and_then(|host| host.rsplit_once('@')).map(|(who, _)| who);
        who.into_iter().chain(parts)
    });
    let mut all = parts.flat_map(|part| part.split(|c: char| !c.is_alphanumeric() && !"-_.~%+".contains(c)).chain([part]));
    (!all.any(|part| part.len() >= 8 && !WORDS.contains(&part) && out.contains(part))).then_some(out)
}

// ---------- saving ----------

/// The text says what was left out besides what every backup leaves out.
pub fn save(settings: &Settings, engine: &Engine, folder: &Path) -> Result<Option<String>, String> {
    let loaded = settings.read(&engine.around());
    let (mut config, mut kept, mut out) = (loaded.config.clone(), Kept::default(), vec![]);
    let is_address = |v: &Value| v.as_str().is_some_and(|t| t.contains("://"));
    for key in keys::all() {
        let mut value = key.get(&mut config);
        if key.guarded()
            && let Value::Array(all) = &mut value
        {
            let before = all.len();
            all.retain(|v| !is_address(v));
            match before - all.len() {
                0 => {}
                1 => out.push("the address of 1 calendar".to_string()),
                n => out.push(format!("the addresses of {n} calendars")),
            }
        }
        // Nobody has said anything about it, and there is no way to write that down.
        if !value.is_null() {
            kept.settings.insert(key.name.into(), value);
        }
    }
    kept.settings.extend(config.searches.iter().map(|(name, address)| (format!("searches.{name}"), address.clone().into())));
    kept.settings.retain(|name, value| {
        let all = value.as_array().map_or(std::slice::from_ref(value), Vec::as_slice);
        let secret = all.iter().any(|v| is_address(v) && keyish(v.as_str().unwrap_or_default()));
        if secret {
            out.push(format!("“{name}”, because its address may have a key in it"));
        }
        !secret
    });
    let text = |kept: &Kept| serde_json::to_vec_pretty(kept).map_err(|e| e.to_string());

    let own = settings.folder();
    match paths::read(&own.join(settings::FILE), settings::LARGEST) {
        Ok(config_text) => {
            let shown = |(name, value): (&String, &Value)| {
                let public = name == "web_search" || name == "catalogues" || name.starts_with("searches.");
                let all = value.as_array().map_or(std::slice::from_ref(value), Vec::as_slice);
                all.iter().filter(|_| public).filter_map(Value::as_str).map(String::from).collect::<Vec<_>>()
            };
            let but: Vec<String> = kept.settings.iter().flat_map(shown).collect();
            let but: Vec<&str> = but.iter().map(String::as_str).collect();
            match scrub(&config_text, &but, &config.calendar.sources) {
                Some(clean) => write(&folder.join(settings::FILE), clean.as_bytes())?,
                None => {
                    out.push(format!("{}, because an address may be in it that can't be taken out. Its settings are saved", settings::FILE))
                }
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", settings::FILE)),
    }
    kept.aliases = config.aliases;
    let before = kept.aliases.len();
    kept.aliases.retain(|_, line| !holds_key(line));
    if kept.aliases.len() < before {
        out.push(format!("{} with a key or a password", amount(before - kept.aliases.len(), "alias", "aliases")));
    }
    write(&folder.join(SETTINGS), &text(&kept)?)?;
    let themes = theme_files(&own.join(THEMES))?;
    if !themes.is_empty() {
        fs::create_dir(folder.join(THEMES)).map_err(|e| e.to_string())?;
    }
    for (name, data) in themes {
        write(&folder.join(THEMES).join(name), &data)?;
    }
    // Whoever asks for the log waits until everything before that is written.
    engine.log(None, 1);
    log::save(settings.state(), folder)?;
    Ok((!out.is_empty()).then(|| out.join(". ")))
}

/// All themes in a folder, by the names of their files. A link counts, since what it leads to counts for the launcher too.
fn theme_files(folder: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let entries = match fs::read_dir(folder) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        entries => entries.map_err(|e| format!("{}: {e}", paths::short(folder)))?,
    };
    let mut all = vec![];
    for path in entries.flatten().map(|e| e.path()) {
        let Some(name) = path.file_name().and_then(|n| n.to_str()).filter(|n| is_theme(n)) else { continue };
        let real = path.canonicalize().map_err(|e| format!("{name}: {e}"))?;
        all.push((name.to_string(), read(&real, THEME)?));
    }
    all.sort();
    if all.len() > MANY { Err(format!("there are more than {MANY} themes")) } else { Ok(all) }
}
fn is_theme(name: &str) -> bool {
    let hidden = |c: char| c.is_control() || c.is_whitespace() || c == '/';
    name.strip_suffix(".toml").is_some_and(|stem| !stem.is_empty() && !stem.starts_with('.') && !stem.contains(hidden)) && name.len() < 200
}

// ---------- restoring ----------

/// What is in the folder and differs from what is here.
#[derive(Default)]
struct Plan {
    /// Settings that anybody may change.
    free: BTreeMap<String, Value>,
    /// Those that the user has to choose, one by one.
    careful: BTreeMap<String, Value>,
    /// Those that no backup changes, and that are different there.
    never: Vec<String>,
    /// All aliases, if they are others than now.
    aliases: Option<BTreeMap<String, String>>,
    themes: Vec<(String, Vec<u8>)>,
    /// Aliases and searches with the name of a command that is here. They would hide it, perhaps even the way back.
    hiding: Vec<String>,
    /// What can't be used, and why.
    bad: Vec<String>,
}

impl Plan {
    /// Its themes, as far as a setting can name them. Only the names count, and those of light ones end like this if they are one of a pair.
    fn coming(&self) -> Vec<Theme> {
        let named = |name: &str| Theme { name: name.into(), light: name.ends_with(LIGHT), ..Theme::default() };
        self.themes.iter().map(|(file, _)| named(file.trim_end_matches(".toml"))).collect()
    }
}

/// `with_themes`: those of the backup come too, so its settings can name them.
fn plan(settings: &Settings, engine: &Engine, folder: &Path, with_themes: bool) -> Result<Plan, String> {
    let (now, mut plan) = (settings.read(&Around::default()), Plan::default());
    for (name, data) in theme_files(&folder.join(THEMES))? {
        let path = settings.folder().join(THEMES).join(&name);
        if paths::read(&path, THEME).is_ok_and(|old| old.as_bytes() == data) {
            continue;
        }
        match path.symlink_metadata() {
            Ok(m) if !m.is_file() => plan.bad.push(format!("the theme {name}, because yours is a link to somewhere else")),
            _ => plan.themes.push((name, data)),
        }
    }
    let file = folder.join(SETTINGS);
    if file.symlink_metadata().is_err() {
        return Ok(plan);
    }
    let kept: Kept =
        serde_json::from_slice(&read(&file, LARGEST)?).map_err(|e| format!("{SETTINGS} can't be read: {}", super::short(&e)))?;
    if kept.settings.len() > MANY || kept.aliases.len() > MANY {
        return Err(format!("{SETTINGS} has more settings than there can be"));
    }
    let coming = if with_themes { plan.coming() } else { vec![] };
    let mut themes: Vec<Theme> = now.themes.iter().cloned().chain(coming).collect();
    following(&mut themes, &Around::default());
    let commands: BTreeSet<String> = engine.commands().into_iter().map(|c| c.name).chain(now.config.commands_off.iter().cloned()).collect();
    let mut config = now.config.clone();
    for (name, value) in kept.settings.into_iter().filter(|(name, _)| !keys::gone(name)) {
        let short = crate::entry::clean(&name).chars().take(60).collect::<String>();
        let here = match name.strip_prefix("searches.") {
            Some(search) => Some(Value::from(now.config.searches.get(search).cloned().unwrap_or_default())),
            None => keys::find(&name).map(|key| key.get(&mut config)),
        };
        if keys::same(here.as_ref(), Some(&value)) {
            continue;
        }
        let search = name.strip_prefix("searches.").filter(|search| !now.config.searches.contains_key(*search));
        if search.is_some_and(|search| commands.contains(&search.to_lowercase())) {
            plan.hiding.push(format!("the search “{}”", short.trim_start_matches("searches.")));
            continue;
        }
        let mut value = match settings::check(&name, value, &themes, "") {
            Ok(value) => value,
            Err(e) => {
                plan.bad.push(format!("“{short}”: {e}"));
                continue;
            }
        };
        if name == "calendar.sources" {
            // Those of this computer stay: a backup has no addresses, so nobody could bring them back.
            let old = here.as_ref().and_then(Value::as_array).cloned().unwrap_or_default();
            if let Value::Array(new) = &mut value {
                let more: Vec<Value> = new.iter().filter(|v| !old.contains(v)).cloned().collect();
                *new = [old, more].concat();
            }
        }
        if keys::same(here.as_ref(), Some(&value)) {
            continue;
        }
        if keys::never_restored(&name) {
            plan.never.push(name);
        } else if keys::careful(&name) {
            plan.careful.insert(name, value);
        } else {
            plan.free.insert(name, value);
        }
    }
    let mut aliases = kept.aliases;
    aliases.retain(|name, line| {
        let fine =
            crate::parse::alias(name, line).is_ok() && line.len() <= 10_000 && crate::entry::clean(line) == *line && !holds_key(line);
        if !fine {
            plan.bad.push(format!("the alias “{}”", crate::entry::clean(name).chars().take(60).collect::<String>()));
        }
        // The user's own that is the same is nothing new.
        let hides = fine && commands.contains(&name.to_lowercase()) && now.config.aliases.get(name) != Some(line);
        if hides {
            plan.hiding.push(format!("the alias “{}”", crate::entry::clean(name).chars().take(60).collect::<String>()));
        }
        fine && !hides
    });
    // What config.toml says anyway stays there.
    aliases.retain(|name, line| now.own_aliases.contains_key(name) || now.config.aliases.get(name) != Some(line));
    // No backup has these, so nobody could bring them back.
    aliases.extend(now.own_aliases.iter().filter(|(_, line)| holds_key(line)).map(|(name, line)| (name.clone(), line.clone())));
    plan.aliases = Some(aliases).filter(|a| *a != now.own_aliases);
    Ok(plan)
}

const CHOOSE: &str = "set:";

/// How a setting is called on the page.
fn called(name: &str) -> String {
    keys::find(name).map_or_else(|| name.into(), |key| key.label.into())
}

/// Its value there.
fn shown(name: &str, value: &Value) -> String {
    keys::find(name).map_or_else(|| value.as_str().unwrap_or_default().into(), |key| key.shown(value))
}

/// Why the user has to choose this setting on its own.
fn careful(name: &str) -> &'static str {
    match name {
        "commands_off" => "It switches these commands off. Look at the whole list",
        "backup.log" => "It says whether your next backups have the log, with everything that you typed",
        "backup.keep" => "With fewer to keep, the next backup deletes those that are here",
        name if name.starts_with("backup.") => "It says where your backups go, and when",
        _ => "It says what runs, what is deleted, or where something is sent or written",
    }
}

/// Those that run programs first: nobody reads a long list to its end.
fn programs_first(lines: Vec<String>) -> Vec<String> {
    let (programs, others): (Vec<_>, Vec<_>) = lines.into_iter().partition(|line| line.contains('$'));
    [programs, others].concat()
}

pub fn look(settings: &Settings, engine: &Engine, folder: &Path) -> Result<Vec<Found>, String> {
    let plan = plan(settings, engine, folder, true)?;
    let found = |id: &str, title: String, (text, more): (String, Vec<String>), warn: &str| Found {
        id: id.into(),
        title,
        text,
        warn: warn.into(),
        more,
    };
    let all = |lines: Vec<String>, between: &str| listing(lines, usize::MAX, between, SETTINGS);
    let mut out = vec![];
    if !plan.free.is_empty() {
        let lines = plan.free.iter().map(|(name, value)| format!("{}: {}", called(name), shown(name, value))).collect();
        out.push(found("settings", "Settings".into(), all(lines, "\n"), ""));
    }
    if !plan.themes.is_empty() {
        let names = plan.themes.iter().map(|t| t.0.trim_end_matches(".toml").into()).collect();
        out.push(found("themes", "Themes of your own".into(), all(names, ", "), ""));
    }
    for (name, value) in &plan.careful {
        let value = match value.as_array() {
            Some(all) => all.iter().map(|v| v.as_str().map_or_else(|| v.to_string(), String::from)).collect(),
            None => vec![shown(name, value)],
        };
        let value = if value.is_empty() { vec!["none".into()] } else { value };
        out.push(found(&format!("{CHOOSE}{name}"), called(name), all(value, "\n"), careful(name)));
    }
    if let Some(aliases) = &plan.aliases {
        let now = settings.read(&Around::default()).own_aliases;
        // Those with a key are ours, and only stay.
        let lines: Vec<String> =
            aliases.iter().filter(|(_, line)| !holds_key(line)).map(|(name, line)| format!("{name} = {line}")).collect();
        let (n, here) = (lines.len(), now.values().filter(|line| !holds_key(line)).count());
        // An empty list says only that there were none then, and not that these should go.
        let title = format!("{}, in place of the {here} that are here", amount(n, "alias", "aliases"));
        let warn = "Each can run anything as soon as you type its name. Look at the lines";
        out.extend((n > 0).then(|| found("aliases", title, all(programs_first(lines), "\n"), warn)));
    }
    let log = log::count(settings.state(), folder)?;
    if let Some(n) = log.entries {
        let mut text = format!("In place of the {} that are here", log.here);
        if log.stay > 0 {
            text += &format!(". {} that no backup has, such as notifications of other apps, stay", log.stay);
        }
        out.push(found("log", format!("The log, {}", amount(n, "entry", "entries")), (text, vec![]), ""));
    }
    if let Some(mut lines) = log.lines.filter(|l| !l.is_empty()) {
        let n = lines.len();
        lines.reverse(); // The Up key finds the last one first.
        let lines = lines.into_iter().map(|l| l.replace('\n', " ⏎ ")).collect();
        let (text, more) = listing(programs_first(lines), 5, "\n", log::LINES);
        let text = format!("In place of the {} that are here:\n{text}", log.typed_here);
        let warn = "They wait behind the Up key, and Enter runs what is there. Look at the lines";
        out.push(found("history", amount(n, "line that was typed", "lines that were typed"), (text, more), warn));
    }
    let (hiding, more) = listing(plan.hiding.clone(), usize::MAX, ", ", SETTINGS);
    let hiding = if plan.hiding.len() == 1 {
        format!("Not offered, because a command has this name: {hiding}")
    } else {
        format!("Not offered, because commands have these names: {hiding}")
    };
    let notes = [(!plan.never.is_empty()).then(|| by_hand(&plan.never)), (!plan.hiding.is_empty()).then_some(hiding)];
    let notes = notes.into_iter().flatten().collect::<Vec<_>>().join("\n");
    if let (Some(first), false) = (out.first_mut(), notes.is_empty()) {
        first.text = format!("{}{}{notes}", first.text, if first.text.is_empty() { "" } else { "\n" });
        first.more.extend(more);
    }
    match (out.is_empty(), plan.bad.first()) {
        (true, None) if !notes.is_empty() => Err(notes),
        (true, None) => Err(super::SAME.into()),
        (true, Some(why)) => Err(why.clone()),
        _ => Ok(out),
    }
}

fn by_hand(names: &[String]) -> String {
    let names: Vec<String> = names.iter().map(|n| called(n)).collect();
    format!("Different in the backup, but only you can change it here: {}", names.join(", "))
}

/// The pieces that were chosen, all of them or none.
pub fn restore(settings: &Settings, engine: &Engine, folder: &Path, wanted: &[String], keep: &Keep) -> Result<Option<String>, String> {
    let wants = |id: &str| wanted.iter().any(|w| w == id);
    let (plan, now) = (plan(settings, engine, folder, wants("themes"))?, settings.read(&engine.around()));
    let mut done = vec![];

    let themes: Vec<Wanted> = plan.themes.iter().filter(|_| wants("themes")).map(|(name, data)| theme(settings, name, data)).collect();
    if !themes.is_empty() {
        done.push(amount(themes.len(), "theme", "themes"));
    }
    let chosen = plan.free.iter().filter(|_| wants("settings"));
    let chosen = chosen.chain(plan.careful.iter().filter(|(name, _)| wants(&format!("{CHOOSE}{name}"))));
    let choices: Vec<(String, Option<Choice>)> = chosen
        .map(|(name, value)| {
            let in_file = now.in_file.get(name);
            // What the files say anyway, or nobody has ever changed, isn't a choice.
            let usual = in_file.cloned().or_else(|| keys::find(name).map(|key| key.default()));
            let choice = Choice { value: value.clone(), instead_of: in_file.cloned() };
            (name.clone(), (!keys::same(usual.as_ref(), Some(value))).then_some(choice))
        })
        .collect();
    if !choices.is_empty() {
        done.push(amount(choices.len(), "setting", "settings"));
    }
    let coming = if wants("themes") { plan.coming() } else { vec![] };
    let aliases = plan.aliases.filter(|_| wants("aliases"));
    if let Some(all) = &aliases {
        done.push(amount(all.len(), "alias", "aliases"));
    }

    let [entries, typed] = ["log", "history"].map(wants);
    let new = (!choices.is_empty() || aliases.is_some()).then_some((choices, aliases));
    let set = |write: &mut Write| match new {
        Some((choices, aliases)) => settings.choose_all(choices, aliases, coming, write).map(drop),
        None => write(&Changed::default(), None),
    };
    let log = |also: &mut dyn FnMut() -> Result<(), String>| match entries || typed {
        true => log::restore(settings.state(), folder, [entries, typed], keep, also).map(Some),
        false => also().map(|()| None),
    };
    keep.json(REPLACED, &[entries, typed])?;
    let counts = all_or_nothing(engine, keep, themes, set, log)?;
    if let Some(([n, lines], bad)) = counts {
        done.extend(entries.then(|| amount(n, "entry of the log", "entries of the log")));
        done.extend(typed.then(|| amount(lines, "typed line", "typed lines")));
        done.extend((bad > 0).then(|| format!("without {bad} that can't be used")));
    }
    if entries {
        engine.shared.store.restored();
        show_again(engine);
    }
    // Mistakes in the settings are in the log already.
    let _ = engine.reload();
    let mut text = if done.is_empty() { "Nothing of the settings".into() } else { format!("Back: {}", done.join(", ")) };
    if !plan.never.is_empty() {
        text += &format!(". {}", by_hand(&plan.never));
    }
    if !plan.bad.is_empty() {
        let first: Vec<&str> = plan.bad.iter().take(5).map(String::as_str).collect();
        text += &format!(". What can't be used: {}", first.join("; "));
    }
    Ok(Some(text))
}

fn theme(settings: &Settings, name: &str, data: &[u8]) -> Wanted {
    Wanted::new(settings.folder().join(THEMES).join(name), data)
}

/// Gets what will be different, and the file for it.
pub(super) type Write<'a> = dyn FnMut(&Changed, Option<New>) -> Result<(), String> + 'a;

/// Themes, settings and the log change together. `log` calls `set` just before what it has done counts, and `set` calls what writes. Until the log
/// is on the disk, everything can be taken back, and that needs no room: when the log finds the disk full, a new file would find it full as well.
pub(super) fn all_or_nothing<T>(
    engine: &Engine,
    keep: &Keep,
    files: Vec<Wanted>,
    set: impl FnOnce(&mut Write) -> Result<(), String>,
    log: impl FnOnce(&mut dyn FnMut() -> Result<(), String>) -> Result<T, String>,
) -> Result<T, String> {
    // Some people have a folder there that only another program writes, such as home-manager.
    let themes = |e: String| if files.is_empty() { e } else { format!("{e}. It works without the themes") };
    let (mut swap, mut set, mut swapped) = (Some(undo::files(keep, files.clone()).map_err(themes)?), Some(set), None);
    // As in `save`. What just ended would be written after the old log is gone, and stay.
    engine.log(None, 1);
    let mut write = |changed: &Changed, new: Option<New>| {
        let Some(mut swap) = swap.take() else { return Ok(()) };
        keep.json(CHANGED, changed)?;
        if let Some(New { file, text }) = new {
            swap.file(file, text.as_bytes())?;
        }
        keep.ready()?;
        swapped = Some(swap.now()?);
        Ok(())
    };
    let done = log(&mut || set.take().map_or(Ok(()), |set| set(&mut write)));
    done.map_err(|e| match &mut swapped {
        Some(all) => all.back_after(e),
        None => e,
    })
}

/// The way back from `restore`, or from this.
pub fn undo(settings: &Settings, engine: &Engine, from: &Path, keep: &Keep) -> Result<Option<String>, String> {
    let (files, mut stay) = undo::files_before(from, keep)?;
    let changed: Changed = undo::json(from, CHANGED)?.unwrap_or_default();
    let replaced: [bool; 2] = undo::json(from, REPLACED)?.unwrap_or_default();
    let there = [log::KEPT_ENTRIES, log::KEPT_LINES].map(|name| from.join(name).is_file());
    let mut done = vec![];
    if !files.is_empty() {
        done.push(amount(files.len(), "theme", "themes"));
    }
    keep.json(REPLACED, &there)?;
    if let Some(highest) = log::highest(from)? {
        engine.shared.last_id.fetch_max(highest, Ordering::Relaxed);
    }
    let mut back = Changed::default();
    let set = |write: &mut Write| {
        let (changed, more) = settings.choose_back(&changed, keep, write)?;
        stay.extend(more);
        back = changed;
        Ok(())
    };
    let log = |also: &mut dyn FnMut() -> Result<(), String>| match there.contains(&true) {
        true => log::undo(settings.state(), from, keep, also),
        false => also().map(|()| [None, None]),
    };
    let [entries, typed] = all_or_nothing(engine, keep, files, set, log)?;
    for (n, one, more) in [(back.settings.len(), "setting", "settings"), (back.aliases.len(), "alias", "aliases")] {
        done.extend((n > 0).then(|| amount(n, one, more)));
    }
    done.extend(entries.map(|n| amount(n, "entry of the log", "entries of the log")));
    done.extend(typed.map(|n| amount(n, "typed line", "typed lines")));
    if entries.is_some() {
        engine.shared.store.restored();
        show_again(engine);
    }
    let _ = engine.reload();
    let mut text = if done.is_empty() { vec![] } else { vec![format!("As before: {}", done.join(", "))] };
    if replaced[0] && !there[0] {
        text.push("You have emptied the log since, so what was in it before is gone".into());
    }
    if replaced[1] && !there[1] {
        text.push("You have forgotten the typed lines since, so those from before are gone".into());
    }
    text.extend(undo::staying(&stay));
    Ok((!text.is_empty()).then(|| text.join(". ")))
}

/// The window shows the log that is there now.
fn show_again(engine: &Engine) {
    engine.send(Event::Cleared);
    engine.log(None, 200).into_iter().for_each(|e| engine.send(Event::Entry(Arc::new(e))));
}
