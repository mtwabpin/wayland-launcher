//! The launcher's own part of a backup: settings, aliases, themes, the log and the history. Saving leaves out what may be a secret. Restoring takes
//! nothing for granted, and switches nothing on that the user hasn't agreed to.
//!
//! In the folder: `settings.json` with every setting and alias as it counts now, `themes/`, the two files of `log.rs`, and `config.toml` for the
//! user to read. That one never comes back by itself, because the launcher never writes there.
use super::{SHOWN, Swap, amount, has_key, log, read, write};
use crate::secrets::holds_key;
use crate::settings::{self, Choice, Settings, keys};
use crate::theme::{Around, LIGHT, Theme, following};
use crate::{Engine, Event, Found, paths};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;

const SETTINGS: &str = "settings.json";
const THEMES: &str = "themes";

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

/// Web addresses in a text, as places in it.
fn addresses(text: &str) -> Vec<std::ops::Range<usize>> {
    let (mut all, mut from) = (vec![], 0);
    while let Some(at) = text[from..].find("://").map(|i| from + i) {
        let scheme = |c: char| c.is_ascii_alphanumeric() || "+.-".contains(c);
        let start = text[from..at].char_indices().rev().take_while(|(_, c)| scheme(*c)).last().map_or(at, |(i, _)| from + i);
        let end = |c: char| c.is_whitespace() || c.is_control() || "\"'<>`,[]".contains(c);
        from = text[at..].find(end).map_or(text.len(), |i| at + i);
        all.push(start..from);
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

/// `config.toml` without the addresses in it, but for these. Also comments have some: an old calendar that is switched off, for example.
/// None: something of a calendar is still there, written in a way that this doesn't know.
fn scrub(text: &str, but: &[&str], calendars: &[String]) -> Option<String> {
    let (mut out, mut at) = (String::new(), 0);
    for range in addresses(text) {
        out += &text[at..range.start];
        let address = &text[range.clone()];
        out += if but.contains(&address) { address } else { "(left out)" };
        at = range.end;
    }
    out += &text[at..];
    let parts = calendars.iter().filter(|c| c.contains("://")).flat_map(|c| c.split('/').skip(3)).filter(|p| p.len() >= 8);
    parts.into_iter().all(|part| !out.contains(part)).then_some(out)
}

// ---------- saving ----------

/// The text says what was left out besides what every backup leaves out.
pub fn save(settings: &Settings, engine: &Engine, folder: &Path) -> Result<Option<String>, String> {
    let loaded = settings.read(&engine.around());
    let (mut config, mut kept, mut out) = (loaded.config.clone(), Kept::default(), vec![]);
    let is_address = |v: &Value| v.as_str().is_some_and(|t| t.contains("://"));
    for key in keys::KEYS {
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
    match fs::read_to_string(own.join(settings::FILE)) {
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
                None => out.push(format!("{}, because an address of a calendar is in it. Its settings are saved", settings::FILE)),
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", settings::FILE)),
    }
    kept.aliases = config.aliases;
    let before = kept.aliases.len();
    kept.aliases.retain(|_, line| !holds_key(line));
    if kept.aliases.len() < before {
        out.push(format!("{} with a key for 2FA codes", amount(before - kept.aliases.len(), "alias", "aliases")));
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
    /// What can't be used, and why.
    bad: Vec<String>,
}

/// `with_themes`: those of the backup come too, so its settings can name them.
fn plan(settings: &Settings, folder: &Path, with_themes: bool) -> Result<Plan, String> {
    let (now, mut plan) = (settings.read(&Around::default()), Plan::default());
    for (name, data) in theme_files(&folder.join(THEMES))? {
        let path = settings.folder().join(THEMES).join(&name);
        if fs::read(&path).is_ok_and(|old| old == data) {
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
    let coming = plan
        .themes
        .iter()
        .filter(|_| with_themes)
        .map(|(file, _)| file.trim_end_matches(".toml"))
        // Only the names count here, and those of light ones end like this if they are one of a pair.
        .map(|name| Theme { name: name.into(), light: name.ends_with(LIGHT), ..Theme::default() });
    let mut themes: Vec<Theme> = now.themes.iter().cloned().chain(coming).collect();
    following(&mut themes, &Around::default());
    let mut config = now.config.clone();
    for (name, value) in kept.settings {
        let short = crate::entry::clean(&name).chars().take(60).collect::<String>();
        let here = match name.strip_prefix("searches.") {
            Some(search) => Some(Value::from(now.config.searches.get(search).cloned().unwrap_or_default())),
            None => keys::find(&name).map(|key| key.get(&mut config)),
        };
        if keys::same(here.as_ref(), Some(&value)) {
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
        } else if keys::careful(&name) || name == "backup.keep" {
            // With fewer to keep, the next backup would delete those that are here.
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
        fine
    });
    // What config.toml says anyway stays there.
    aliases.retain(|name, line| now.own_aliases.contains_key(name) || now.config.aliases.get(name) != Some(line));
    plan.aliases = Some(aliases).filter(|a| *a != now.own_aliases);
    Ok(plan)
}

const CHOOSE: &str = "set:";

/// How a setting is called on the page.
fn called(name: &str) -> String {
    keys::find(name).map_or_else(|| name.into(), |key| key.label.into())
}

/// Its value there. The end of a very long one stays out.
fn shown(name: &str, value: &Value) -> String {
    let text = keys::find(name).map_or_else(|| value.as_str().unwrap_or_default().into(), |key| key.shown(value));
    if text.chars().count() <= 500 { text } else { text.chars().take(499).chain(['…']).collect() }
}

pub fn look(settings: &Settings, folder: &Path) -> Result<Vec<Found>, String> {
    let plan = plan(settings, folder, true)?;
    let names = |all: &mut dyn Iterator<Item = String>| all.collect::<Vec<_>>().join(", ");
    let found = |id: &str, title: String, text: String, warn: &str| Found { id: id.into(), title, text, warn: warn.into() };
    let mut out = vec![];
    if !plan.free.is_empty() {
        out.push(found(
            "settings",
            "Settings".into(),
            names(&mut plan.free.iter().map(|(name, value)| format!("{}: {}", called(name), shown(name, value)))),
            "",
        ));
    }
    if !plan.themes.is_empty() {
        out.push(found(
            "themes",
            "Themes of your own".into(),
            names(&mut plan.themes.iter().map(|t| t.0.trim_end_matches(".toml").into())),
            "",
        ));
    }
    for (name, value) in &plan.careful {
        let warn = "It says what runs, what is deleted, or where something is sent or written";
        out.push(found(&format!("{CHOOSE}{name}"), called(name), shown(name, value), warn));
    }
    if let Some(aliases) = &plan.aliases {
        // Those that run programs first: nobody reads a long list to its end.
        let (programs, others): (Vec<_>, Vec<_>) = aliases.iter().partition(|(_, line)| line.contains('$'));
        let (mut lines, mut room) = (vec![], SHOWN);
        for (name, line) in programs.into_iter().chain(others) {
            let line = format!("{name} = {line}");
            room = room.saturating_sub(line.chars().count() + 1);
            if room == 0 {
                break;
            }
            lines.push(line);
        }
        let mut warn = "Each can run anything as soon as you type its name. Look at the lines".to_string();
        if lines.len() < aliases.len() {
            warn += &format!(". {} of them don't fit here: they are in {SETTINGS} in the backup", aliases.len() - lines.len());
        }
        out.push(found("aliases", amount(aliases.len(), "alias", "aliases"), lines.join("\n"), &warn));
    }
    let [(entries, here), (typed, before)] = log::count(settings.state(), folder)?;
    if let Some(n) = entries {
        out.push(found("log", format!("The log, {}", amount(n, "entry", "entries")), format!("In place of the {here} that are here"), ""));
    }
    if let Some(n) = typed {
        let text = format!("For the Up key, in place of the {before} that are here");
        out.push(found("history", amount(n, "line that you typed", "lines that you typed"), text, ""));
    }
    if let (Some(first), false) = (out.first_mut(), plan.never.is_empty()) {
        first.text = format!("{}{}{}", first.text, if first.text.is_empty() { "" } else { ". " }, by_hand(&plan.never));
    }
    match (out.is_empty(), plan.bad.first()) {
        (true, None) if !plan.never.is_empty() => Err(by_hand(&plan.never)),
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
pub fn restore(settings: &Settings, engine: &Engine, folder: &Path, wanted: &[String]) -> Result<Option<String>, String> {
    let wants = |id: &str| wanted.iter().any(|w| w == id);
    let (plan, now) = (plan(settings, folder, wants("themes"))?, settings.read(&engine.around()));
    let mut done = vec![];

    let mut swap = Swap::default();
    if wants("themes") && !plan.themes.is_empty() {
        for (name, data) in &plan.themes {
            swap.file(settings.folder().join(THEMES).join(name), data)?;
        }
        done.push(amount(plan.themes.len(), "theme", "themes"));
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
    let aliases = plan.aliases.filter(|_| wants("aliases"));
    if let Some(all) = &aliases {
        done.push(amount(all.len(), "alias", "aliases"));
    }

    let (mut swapped, mut before) = (None, None);
    let also = || {
        swapped = Some(swap.now()?);
        if !choices.is_empty() || aliases.is_some() {
            before = Some(settings.choose_all(choices, aliases)?);
        }
        Ok(())
    };
    let [entries, typed] = ["log", "history"].map(wants);
    // As in `save`. What just ended would be written after the old log is gone, and stay.
    engine.log(None, 1);
    let result =
        if entries || typed { log::restore(settings.state(), folder, entries, typed, also).map(Some) } else { also().map(|()| None) };
    let counts = result.inspect_err(|_| {
        if let Some(s) = &mut swapped {
            s.back();
        }
        if let Some((choices, aliases)) = before.take()
            && let Err(e) = settings.choose_all(choices, aliases)
        {
            crate::complain(e);
        }
    })?;
    drop(swapped);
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

/// The window shows the log that is there now.
fn show_again(engine: &Engine) {
    engine.send(Event::Cleared);
    engine.log(None, 200).into_iter().for_each(|e| engine.send(Event::Entry(Arc::new(e))));
}
