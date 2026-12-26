//! `config` with a name, `undo`, and what commands and the page do to the settings.
use super::{EXACT, Own, item, no_setting};
use crate::engine::only_the_user;
use crate::provider::{CommandInfo, Output};
use crate::settings::keys::{Care, Key, Kind as Fits};
use crate::settings::{self, Choice as Chosen, Loaded, SEARCHES, keys};
use crate::{Action, Block, Choice, Engine, Item, Kind, Line, Tone, config::Config, lock, parse, paths};
use serde_json::Value;

/// How many changes “undo” can take back.
const STEPS: usize = 100;

/// What was there before a change.
#[derive(Clone, Default)]
pub struct Before {
    settings: Vec<(String, Option<Chosen>)>,
    aliases: Vec<(String, Option<String>)>,
    /// From a slider or something like it on the page, which may still move.
    moving: bool,
    /// Not a change of the user's, but the place where a backup came back. “undo” doesn't go over it.
    restored: bool,
}

/// `searches.gh`: “gh”.
fn search_name(name: &str) -> Option<&str> {
    name.strip_prefix(SEARCHES)?.strip_prefix('.')
}

pub fn exists(name: &str) -> bool {
    keys::find(name).is_some() || search_name(name).is_some()
}

/// The value of a setting for the user to read.
pub fn shown(config: &Config, name: &str) -> String {
    match (keys::find(name), search_name(name)) {
        (Some(key), _) => key.shown(&key.get(&mut config.clone())),
        (None, Some(search)) => config.searches.get(search).cloned().unwrap_or("none".into()),
        _ => String::new(),
    }
}

/// The same for a value that isn't the one in use.
pub fn shown_as(name: &str, value: &Value) -> String {
    match keys::find(name) {
        Some(key) => key.shown(value),
        None => value.as_str().filter(|a| !a.is_empty()).unwrap_or("none").into(),
    }
}

/// Where the value of a setting comes from.
pub fn origin(loaded: &Loaded, name: &str) -> &'static str {
    if loaded.chosen.contains_key(name) {
        "changed here"
    } else if loaded.in_file.contains_key(name) {
        settings::FILE
    } else if loaded.doubtful.contains(name) {
        "off, because of a mistake"
    } else {
        ""
    }
}

/// One word of a line, in quotes if it needs them.
pub fn quoted(word: &str) -> String {
    let plain = !word.contains(['|', '&']) && parse::words(word).is_ok_and(|w| w == [word]);
    if plain { word.into() } else { format!("\"{}\"", word.replace('\\', "\\\\").replace('"', "\\\"")) }
}

/// The address of a calendar can have a key in it. So a line with one is never kept, also when the name of the setting is misspelled.
pub fn secret(line: &str) -> bool {
    let (word, rest) = parse::first_word(line);
    let (first, after) = parse::first_word(rest);
    let rest = if ["set", "get"].contains(&first) { after } else { rest };
    let name = rest.split(|c: char| c.is_whitespace() || c == '=').next().unwrap_or_default();
    match word {
        "config" => keys::find(name).is_some_and(Key::guarded) || (!exists(name) && rest.contains("://")),
        "alias" => rest.contains("://") && keys::KEYS.iter().any(|k| k.guarded() && rest.contains(k.name)),
        _ => false,
    }
}

impl Own {
    // ---------- changes ----------

    /// Change one setting, or let the files decide again with Null. `written` is how the user wrote the value, for the message when it doesn't fit.
    pub fn set(&self, engine: &Engine, name: &str, value: Value, written: &str, moving: bool) -> Result<(), String> {
        let choice = {
            let loaded = &self.state.lock().unwrap().loaded;
            let in_file = loaded.in_file.get(name);
            if !exists(name) {
                return Err(no_setting(name));
            }
            if value.is_null() {
                None
            } else {
                let value = settings::check(name, value, &loaded.themes, written)?;
                let key = keys::find(name);
                let texts = |value: Value| match value {
                    Value::Array(all) => all,
                    one => vec![one],
                };
                // What the user wrote into the file by hand may stay there.
                let known = key.map_or(vec![], |key| texts(key.get(&mut loaded.config.clone())));
                let new: Vec<Value> = texts(value.clone()).into_iter().filter(|one| !known.contains(one)).collect();
                if new.iter().filter_map(Value::as_str).any(crate::secrets::names_key) {
                    return Err("this looks like a key, and settings are kept in a file. So nothing was saved".into());
                }
                if key.is_some_and(Key::guarded) && new.iter().filter_map(Value::as_str).any(|text| text.contains("://")) {
                    return Err("an address can have a key in it, and settings are kept in a file. “agenda add <address>” keeps it in the keyring. \
                                So nothing was saved"
                        .into());
                }
                if loaded.doubtful.contains(name) {
                    return Err(format!(
                        "“{name}” stays off, because there is a mistake about it in {}. “config” shows it",
                        settings::FILE
                    ));
                }
                // What it is anyway needn't be remembered.
                let without = in_file.cloned().or_else(|| settings::default(name));
                (!keys::same(without.as_ref(), Some(&value))).then(|| Chosen { value, instead_of: in_file.cloned() })
            }
        };
        self.change(engine, vec![(name.into(), choice)], moving)
    }

    /// Several at once, which are one step for “undo”.
    fn change(&self, engine: &Engine, new: Vec<(String, Option<Chosen>)>, moving: bool) -> Result<(), String> {
        let before = self.settings.choose_settings(new.clone())?;
        if before.iter().any(|b| !new.contains(b)) {
            self.remember(Before { settings: before, moving, ..Before::default() });
        }
        self.apply(engine, false);
        Ok(())
    }

    pub fn set_alias(&self, engine: &Engine, name: &str, line: Option<&str>) -> Result<(), String> {
        if line.is_some_and(|line| engine.has_key(line)) {
            return Err("this line has a key or a private address in it, and an alias is kept in a file. So nothing was saved".into());
        }
        let before = self.settings.choose_alias(name, line)?;
        if before.as_deref() != line {
            self.remember(Before { aliases: vec![(name.into(), before)], ..Before::default() });
        }
        self.apply(engine, false);
        Ok(())
    }

    /// Change a list, such as the folders for `find`.
    pub fn set_list(&self, engine: &Engine, key: &Key, change: impl FnOnce(&mut Vec<Value>) -> Result<(), String>) -> Result<(), String> {
        let mut all = match key.get(&mut self.state.lock().unwrap().loaded.config.clone()) {
            Value::Array(all) => all,
            _ => vec![],
        };
        change(&mut all)?;
        let written = Value::from(all.clone()).to_string();
        self.set(engine, key.name, all.into(), &written, false)
    }

    fn remember(&self, new: Before) {
        let names = |b: &Before| b.settings.iter().map(|s| s.0.clone()).collect::<Vec<_>>();
        // Moving a slider is one step, however many values it went through.
        let moves = |name: &String| keys::find(name).is_some_and(|k| matches!(k.kind, Fits::Number { .. } | Fits::Theme));
        let mut all = lock(&self.before);
        if new.moving && names(&new).iter().all(moves) && all.last().is_some_and(|last| last.moving && names(last) == names(&new)) {
            return;
        }
        if all.len() >= STEPS {
            let oldest = all.iter().position(|b| !b.restored);
            if let Some(i) = oldest {
                all.remove(i);
            }
        }
        all.push(new);
    }

    /// The page is closed: what comes next is another step.
    pub fn settled(&self) {
        lock(&self.before).iter_mut().for_each(|b| b.moving = false);
    }

    /// A backup came back. What was changed before it has nothing to do with what is here now.
    pub fn restored(&self) {
        *lock(&self.before) = vec![Before { restored: true, ..Before::default() }];
    }

    pub fn undo(&self, engine: &Engine, out: &Output) -> Result<(), String> {
        only_the_user(out)?;
        let before = {
            let mut all = lock(&self.before);
            let last = all.last().ok_or("no setting and no alias was changed here since the launcher started")?.clone();
            if last.restored {
                return Err("the last change was a backup that was restored. “backup undo” takes it back".into());
            }
            if !last.settings.is_empty() {
                self.settings.choose_settings(last.settings.clone())?;
            }
            for (name, line) in &last.aliases {
                self.settings.choose_alias(name, line.as_deref())?;
            }
            all.pop();
            last
        };
        self.apply(engine, false);
        let config = engine.config();
        for (name, _) in before.settings.iter().rev() {
            out.text(&format!("{name} is {} again.", shown(&config, name)));
        }
        for (name, _) in &before.aliases {
            out.text(&match config.aliases.get(name) {
                Some(line) => format!("{name} = {line} again."),
                None => format!("The alias “{name}” is gone again."),
            });
        }
        Ok(())
    }

    // ---------- the command ----------

    pub fn config(&self, engine: &Engine, what: &str, out: &Output) -> Result<(), String> {
        let (first, rest) = parse::first_word(what);
        match (first, rest) {
            ("" | "reload", "") => {
                self.everything(engine, first == "reload", out);
                Ok(())
            }
            ("reset", _) => self.reset(engine, rest, out),
            ("set", _) if !rest.is_empty() => self.one(engine, rest, out),
            ("get", _) if !rest.is_empty() => self.one(engine, parse::first_word(rest).0, out),
            _ => self.one(engine, what, out),
        }
    }

    fn everything(&self, engine: &Engine, reload: bool, out: &Output) {
        if reload {
            self.apply(engine, true);
        }
        let loaded = self.state.lock().unwrap().loaded.clone();
        let file = self.settings.folder().join(settings::FILE);
        out.text(&match file.exists() {
            true => format!("Settings from {}", paths::short(&file)),
            false => format!("There is no {} yet, so nothing is changed there.", paths::short(&file)),
        });
        let row = |name: String| vec![name.clone(), shown(&loaded.config, &name), origin(&loaded, &name).into()];
        let mut rows: Vec<Vec<String>> = keys::KEYS.iter().map(|k| row(k.name.into())).collect();
        rows.extend(loaded.config.searches.keys().map(|name| row(format!("{SEARCHES}.{name}"))));
        rows.push(vec!["aliases".into(), loaded.config.aliases.len().to_string(), String::new()]);
        out.block(Block::Table { head: vec!["Setting".into(), "Value".into(), "From".into()], rows });
        if !loaded.problems.is_empty() {
            out.block(Block::Text(loaded.problems.iter().map(|p| Line::toned(p, Tone::Warn)).collect()));
        }
        out.dim("“config glass 0.2” changes one, “config glass” says more about it, and “settings” shows them all on a page.");
    }

    /// `glass`, `glass 0.2`, `glass = 0.2`, `files.folders + ~/Music`, and `glass =`, which takes it back.
    pub fn one(&self, engine: &Engine, what: &str, out: &Output) -> Result<(), String> {
        let end = what.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(what.len());
        let (name, rest) = (&what[..end], what[end..].trim());
        if name == "aliases" {
            return Err("aliases have a command of their own: alias gs = $ git status".into());
        }
        if !exists(name) {
            return Err(no_setting(name));
        }
        let value = rest.strip_prefix('=').unwrap_or(rest).trim();
        if value.is_empty() {
            return if rest.is_empty() { self.describe(name, out) } else { self.reset(engine, name, out) };
        }
        only_the_user(out)?;
        let (before, commands) = (shown(&engine.config(), name), engine.commands());
        let sign = value.split_once(char::is_whitespace).filter(|(sign, _)| ["+", "-"].contains(sign));
        match (keys::find(name), sign) {
            (Some(key), Some((sign, words))) if matches!(key.kind, Fits::List(_)) => {
                let words = parse::words(words)?;
                self.set_list(engine, key, |all| add_or_remove(key, all, sign == "+", words))?;
            }
            (Some(key), _) => self.set(engine, name, key.typed(value), value, false)?,
            (None, _) => self.set(engine, name, if value == "none" { "".into() } else { value.into() }, value, false)?,
        }
        self.changed(engine, name, &before, &commands, out);
        Ok(())
    }

    /// Say what became of it, and what one should know about it. `commands`: those from before.
    fn changed(&self, engine: &Engine, name: &str, before: &str, commands: &[CommandInfo], out: &Output) {
        let config = engine.config();
        let now = shown(&config, name);
        if now == *before {
            return out.text(&format!("{name} is {now}, as it was."));
        }
        out.text(&format!("{name} is {now} now, instead of {before}. “undo” takes it back."));
        if let Some(key) = keys::find(name).filter(|k| k.care == Care::Off && k.get(&mut (*config).clone()) != k.default()) {
            out.dim(key.about);
        }
        if name == "commands_off" {
            let unknown = |c: &&str| !commands.iter().any(|known| known.name == *c) && !before.split(", ").any(|b| b == *c);
            let unknown: Vec<_> = config.commands_off.iter().map(String::as_str).filter(unknown).collect();
            if !unknown.is_empty() {
                out.dim(&format!("There is no command with this name now: {}", unknown.join(", ")));
            }
        }
        if let Some(search) = search_name(name).filter(|s| config.searches.contains_key(*s)) {
            let about = engine.commands().into_iter().find(|c| c.name == search).map(|c| c.about).unwrap_or_default();
            out.dim(&match about.starts_with("Search ") {
                true => format!("“{search} some words” searches there."),
                false => format!("“{search}” is another command, so this one needs another name."),
            });
        }
    }

    fn describe(&self, name: &str, out: &Output) -> Result<(), String> {
        let loaded = self.state.lock().unwrap().loaded.clone();
        if let Some(search) = search_name(name).filter(|s| !loaded.config.searches.contains_key(*s)) {
            return Err(format!("There is no search “{}”. This makes one: config {name} https://example.org/?q=%s", keys::short(search)));
        }
        out.text(&format!("{name} is {}", shown(&loaded.config, name)));
        if let Some(key) = keys::find(name) {
            out.dim(&format!("{}. {}.", key.label, key.about.trim_end_matches('.')));
            out.dim(&format!("It can be {}.", key.expected()));
            if let Fits::List(_) = key.kind {
                out.dim(&format!("“config {name} + {}” adds one, and “-” takes one away.", quoted(key.example())));
            }
        }
        let otherwise = || match loaded.in_file.get(name) {
            Some(v) => format!("{} says {}", settings::FILE, shown_as(name, v)),
            None => format!("without that it is {}", settings::default(name).map(|v| shown_as(name, &v)).unwrap_or_default()),
        };
        match origin(&loaded, name) {
            "" => {}
            "changed here" => out.dim(&format!("Changed here; {}. “config reset {name}” takes it back.", otherwise())),
            from if from == settings::FILE => out.dim(&format!("From {}.", settings::FILE)),
            _ => {
                let problem = |p: &&String| p.contains(name) || p.contains(name.rsplit('.').next().unwrap_or(name));
                out.dim(&format!("Off, because there is a mistake about it in {}.", settings::FILE));
                loaded.problems.iter().filter(problem).for_each(|p| out.dim(p));
            }
        }
        Ok(())
    }

    /// Let the files decide again.
    pub fn reset(&self, engine: &Engine, name: &str, out: &Output) -> Result<(), String> {
        let loaded = self.state.lock().unwrap().loaded.clone();
        let changed = || match loaded.chosen.keys().cloned().collect::<Vec<_>>().join(", ") {
            none if none.is_empty() => "Nothing is changed here".to_string(),
            all => format!("Changed here: {all}"),
        };
        if name.is_empty() {
            return Err(format!("this needs the name of a setting, or “all”. {}", changed()));
        }
        if name != "all" && !exists(name) {
            return Err(no_setting(name));
        }
        match name {
            "all" if loaded.chosen.is_empty() => {
                out.text(&format!("{}.", changed()));
                Ok(())
            }
            "all" => self.take_back(engine, loaded.chosen.into_keys().collect(), out),
            one => self.take_back(engine, vec![one.into()], out),
        }
    }

    /// Let the files decide again about all of these, as one step for “undo”.
    pub fn take_back(&self, engine: &Engine, names: Vec<String>, out: &Output) -> Result<(), String> {
        only_the_user(out)?;
        let chosen = self.state.lock().unwrap().loaded.chosen.clone();
        // Also one that is kept but doesn't count, such as a theme that is gone.
        self.change(engine, names.iter().map(|n| (n.clone(), None)).collect(), false)?;
        let config = engine.config();
        for name in &names {
            let now = shown(&config, name);
            out.text(&match chosen.contains_key(name) {
                true => format!("{name} is {now} again."),
                false => format!("{name} isn't changed here. It is {now}."),
            });
        }
        if names.iter().any(|n| chosen.contains_key(n)) {
            out.dim("“undo” brings back what it was.");
        }
        Ok(())
    }

    // ---------- while it is typed ----------

    /// Names and values to complete “config gl” and “config clipboard o”.
    pub fn complete(&self, text: &str) -> Vec<Item> {
        const MOST: usize = 8;
        let (word, rest) = parse::first_word(text);
        if word != "config" || text.trim_start().len() == word.len() {
            return vec![];
        }
        let loaded = self.state.lock().unwrap().loaded.clone();
        let (name, value) = match rest.split_once(char::is_whitespace) {
            Some((name, value)) => (name, Some(value.trim_start().to_lowercase())),
            None => (rest, text.ends_with(char::is_whitespace).then(String::new)),
        };
        if let (Some(key), Some(start)) = (keys::find(name), value) {
            let now = key.shown(&key.get(&mut loaded.config.clone()));
            let all: Vec<&str> = match &key.kind {
                Fits::Switch => vec!["on", "off"],
                Fits::Choice(all) => all.to_vec(),
                Fits::Theme => loaded.themes.iter().map(|t| t.name.as_str()).collect(),
                _ => vec![],
            };
            let exact = all.contains(&start.as_str());
            let fits = all.into_iter().filter(|v| v.starts_with(&start) && *v != now && *v != start);
            let one = |v: &str| {
                let line = format!("config {name} {v}");
                let score = if start.is_empty() || exact { EXACT - 1 } else { EXACT + 1 };
                let choice = if key.care == Care::Free { Choice::Free } else { Choice::ByHand };
                let about = format!("{}. Now: {now}", key.label);
                Item { choice, ..item(format!("config:{name}:{v}"), line.clone(), &about, Kind::Command, score, Action::Run(line)) }
            };
            return fits.take(MOST).map(one).collect();
        }
        if rest.contains(char::is_whitespace) || rest.contains('=') {
            return vec![];
        }
        let start = rest.to_lowercase();
        let known = start.is_empty() || exists(rest) || ["reload", "reset", "set", "get"].contains(&rest);
        // “idle” finds “wallpaper.idle”.
        let fits = |name: &str| name != start && (name.starts_with(&start) || name.split('.').skip(1).any(|part| part.starts_with(&start)));
        let mut names: Vec<(String, &str)> = keys::KEYS.iter().map(|k| (k.name.to_string(), k.label)).collect();
        names.extend(loaded.config.searches.keys().map(|s| (format!("{SEARCHES}.{s}"), "A search")));
        let one = |(name, label): (String, &str)| {
            let score = if known { EXACT - 1 } else { EXACT + 1 };
            let about = format!("{label}. Now: {}", shown(&loaded.config, &name));
            item(format!("config:{name}"), format!("config {name}"), &about, Kind::Command, score, Action::Fill(format!("config {name} ")))
        };
        names.into_iter().filter(|n| fits(&n.0)).take(MOST).map(one).collect()
    }
}

fn add_or_remove(key: &Key, all: &mut Vec<Value>, add: bool, words: Vec<String>) -> Result<(), String> {
    for word in words {
        match all.iter().position(|v| v.as_str() == Some(word.as_str())) {
            None if add => all.push(word.into()),
            Some(at) if !add => drop(all.remove(at)),
            Some(_) => {}
            None if key.guarded() => return Err(format!("this isn't in “{}”", key.name)),
            None => return Err(format!("“{}” isn't in “{}”", keys::short(&word), key.name)),
        }
    }
    Ok(())
}
