//! Reads the settings: `config.toml` and `themes/*.toml`. The launcher never writes there, because on NixOS nobody can. What is chosen with a
//! command or on the page is kept in the state folder. Which settings there are is in `keys.rs`.
pub mod keys;

use crate::config::Config;
use crate::entry::clean;
use crate::saved::undo::{self, Keep};
use crate::theme::{Around, Theme, following, readable};
use crate::{EntryId, lock, parse, paths};
use keys::{Key, short};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, TryLockError};
use std::io::ErrorKind;
use std::ops::Range;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use toml::de::{DeTable, DeValue};

pub const FILE: &str = "config.toml";
const THEMES: &str = "themes";
/// More than any settings or colours need.
pub const LARGEST: u64 = 1 << 20;
const CHOSEN: &str = "chosen.json";
/// More than anybody has, in a backup that somebody else may have written.
const MOST_SETTINGS: usize = 1000;
const MOST_ALIASES: usize = 5000;

/// Where settings come from: folders with a `config.toml`, the later ones win.
pub struct Settings {
    folders: Vec<PathBuf>,
    state: PathBuf,
    /// Held while something chosen is read, changed and written.
    saving: Mutex<()>,
}

/// The result of reading them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loaded {
    pub config: Config,
    pub themes: Vec<Theme>,
    /// "config.toml, line 3: ...". Everything without a mistake applies.
    pub problems: Vec<String>,
    /// The aliases that were set with the command.
    pub own_aliases: BTreeMap<String, String>,
    /// What the files say, for each setting that they name: "wallpaper.idle", "searches.yt".
    pub in_file: BTreeMap<String, Value>,
    /// What was chosen here instead, as far as it counts.
    pub chosen: BTreeMap<String, Value>,
    /// What was chosen here and doesn't count any more, because the user's own file says something else since. It can be forgotten: this is only sure
    /// when nothing in that file is wrong.
    pub over: Vec<String>,
    /// Settings that are off until the user switches them on, and about which there is a mistake in the files.
    pub doubtful: BTreeSet<&'static str>,
}

/// What was chosen with a command or on the page, as it is kept in `chosen.json`:
///
/// ```json
/// {
///   "settings": {
///     "theme": { "value": "nord", "instead_of": null },
///     "wallpaper.idle": { "value": 60, "instead_of": 300 },
///     "searches.gh": { "value": "https://github.com/search?q=%s", "instead_of": null }
///   },
///   "theme": { "name": "nord", "instead_of": null },
///   "aliases": { "gs": "$ git status" },
///   "notice": 1234
/// }
/// ```
/// - `settings`: by the names in `keys::all`, and "searches." with the user's name for it. `value` is what config.toml would have, as `check` returned
///   it: true, 5, 0.5, "text" or ["a", "b"]. `instead_of` is what config.toml said then, null if nothing.
/// - `theme`: the one of `settings` again, only for a launcher from before there were others. Whoever writes this file in another way can leave it out.
/// - `aliases`: only those that were made with the command. They come before those in config.toml.
/// - `notice`: an entry in the log of this computer, so it means nothing anywhere else.
///
/// Whatever is missing or unknown does no harm, and a value that doesn't fit is left out when it is read.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Chosen {
    /// The one in `settings` once more, as drop 7 and older ones know it. It counts only when `settings` has none.
    theme: Option<ChosenTheme>,
    settings: BTreeMap<String, Choice>,
    aliases: BTreeMap<String, String>,
    /// The entry in the log that says what is wrong with the settings.
    notice: Option<EntryId>,
}

/// It counts until the files say something else than they did when it was chosen, or name this setting for the first time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub value: Value,
    pub instead_of: Option<Value>,
}

/// Settings and aliases by name, each as it was before and as it is after. None: the user had or has chosen nothing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Changed {
    pub settings: BTreeMap<String, [Option<Choice>; 2]>,
    pub aliases: BTreeMap<String, [Option<String>; 2]>,
}

/// What `Settings` wants to have in its file.
pub struct New {
    pub file: PathBuf,
    pub text: String,
}

#[derive(Serialize, Deserialize)]
struct ChosenTheme {
    name: String,
    instead_of: Option<String>,
}

impl Default for Settings {
    /// The system's settings, for example from NixOS in /etc/xdg, and then the user's.
    fn default() -> Settings {
        let mut folders = paths::system_config();
        folders.push(paths::config());
        Settings::new(folders, paths::state())
    }
}

impl Settings {
    pub fn new(folders: Vec<PathBuf>, state: PathBuf) -> Settings {
        Settings { folders, state, saving: Mutex::default() }
    }

    /// Where `chosen.json` is.
    #[allow(dead_code)] // For the backup, saved.rs.
    pub(crate) fn state(&self) -> &Path {
        &self.state
    }

    /// The user's own folder.
    pub fn folder(&self) -> &Path {
        self.folders.last().expect("at least one folder")
    }

    /// `around` is what a theme can follow, as it is now.
    pub fn read(&self, around: &Around) -> Loaded {
        let mut out = Loaded { themes: Theme::built_in(), ..Loaded::default() };
        for folder in &self.folders {
            read_themes(&folder.join(THEMES), &mut out);
        }
        // Those of the user are there already, so they win.
        following(&mut out.themes, around);
        // What the user's own file says, if there is no mistake in it.
        let mut own = BTreeSet::new();
        for folder in &self.folders {
            let path = folder.join(FILE);
            let before = out.problems.len();
            let earlier = std::mem::take(&mut out.in_file);
            match read(&path, &mut out.problems) {
                Some(text) => {
                    let name = if folder == self.folder() { FILE.into() } else { paths::short(&path) };
                    read_config(name, &text, &mut out);
                }
                // Perhaps it says that something is off.
                None if out.problems.len() > before => keys::all().for_each(|key| out.doubt(key)),
                None => {}
            }
            if folder == self.folder() && out.problems.len() == before {
                own = out.in_file.keys().cloned().collect();
            }
            for (name, value) in earlier {
                if !out.doubtful.contains(name.as_str()) {
                    out.in_file.entry(name).or_insert(value);
                }
            }
        }
        let chosen = self.chosen();
        for (name, choice) in chosen.settings {
            let now = out.in_file.get(&name);
            if out.doubtful.contains(name.as_str()) {
                continue;
            }
            if keys::same(choice.instead_of.as_ref(), now) {
                // Also what is kept is only taken when it fits: a theme may be gone.
                if let Ok(value) = check(&name, choice.value, &out.themes, "") {
                    out.put(&name, &value);
                    out.chosen.insert(name, value);
                }
            } else if own.contains(&name) {
                out.over.push(name);
            }
        }
        out.config.aliases.extend(chosen.aliases.clone());
        out.own_aliases = chosen.aliases;
        out
    }

    /// The folders to watch. A link is followed, since the file it leads to can be edited too.
    pub fn watched(&self) -> Vec<PathBuf> {
        let mut out = vec![];
        for folder in &self.folders {
            let themes = folder.join(THEMES);
            let files = fs::read_dir(&themes).into_iter().flatten().flatten().map(|f| f.path());
            for file in files.chain([folder.join(FILE), themes.clone(), folder.clone()]) {
                if let Some(real) = file.canonicalize().ok().and_then(|f| Some(f.parent()?.to_path_buf())) {
                    out.push(real);
                }
            }
            out.extend([folder.clone(), themes]);
        }
        out.sort();
        out.dedup();
        out
    }

    fn chosen(&self) -> Chosen {
        let text = paths::read(&self.state.join(CHOSEN), paths::OURS).ok();
        let mut chosen: Chosen = text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        if let Some(ChosenTheme { name, instead_of }) = chosen.theme.take() {
            chosen.settings.entry("theme".into()).or_insert(Choice { value: name.into(), instead_of: instead_of.map(Value::from) });
        }
        chosen
    }

    /// Between reading the file and writing it nobody else does the same, also no launcher in another session: what that one has just set would be gone.
    /// Until the file is closed. It is one of its own, because the other one is replaced. Where a disk knows no locks, it goes on without.
    fn alone(&self) -> Result<Option<fs::File>, String> {
        let open = || {
            paths::private(&self.state)?;
            let file = self.state.join(format!("{CHOSEN}.lock"));
            fs::OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(file)
        };
        let Ok(held) = open() else { return Ok(None) }; // Saving says what is wrong there.
        let until = Instant::now() + Duration::from_secs(1); // The others need a few milliseconds.
        loop {
            match held.try_lock() {
                Ok(()) => return Ok(Some(held)),
                Err(TryLockError::Error(_)) => return Ok(None),
                Err(TryLockError::WouldBlock) if Instant::now() < until => std::thread::sleep(Duration::from_millis(5)),
                Err(TryLockError::WouldBlock) => return Err("another launcher is changing the settings right now. Try again".into()),
            }
        }
    }

    fn choose(&self, change: impl FnOnce(&mut Chosen)) -> Result<(), String> {
        let _one_at_a_time = lock(&self.saving);
        let _nobody_else = self.alone()?;
        let mut chosen = self.chosen();
        change(&mut chosen);
        let (file, new) = (self.state.join(CHOSEN), self.state.join(format!("{CHOSEN}.new")));
        let text = text(&mut chosen);
        let save = || {
            paths::private(&self.state)?;
            fs::write(&new, text)?;
            fs::rename(&new, &file)
        };
        save().map_err(|e| format!("can't save this in {}: {e}", paths::short(&file)))
    }

    /// The same for a change that belongs to a larger one: `write` puts the new text into the file, together with everything else, so that all of it
    /// can be taken back. After an error nothing is different.
    fn choose_with(
        &self,
        change: impl FnOnce(&mut Chosen) -> Changed,
        write: impl FnOnce(&Changed, Option<New>) -> Result<(), String>,
    ) -> Result<Changed, String> {
        let _one_at_a_time = lock(&self.saving);
        let _nobody_else = self.alone()?;
        let mut chosen = self.chosen();
        let changed = change(&mut chosen);
        for (name, [_, new]) in &changed.settings {
            put(&mut chosen.settings, name, new);
        }
        for (name, [_, new]) in &changed.aliases {
            put(&mut chosen.aliases, name, new);
        }
        let new = New { file: self.state.join(CHOSEN), text: text(&mut chosen) };
        write(&changed, (changed != Changed::default()).then_some(new))?;
        Ok(changed)
    }

    /// Set these settings, each as `check` returned it, or let the files decide again with None. The way back is the same call with what it returns.
    pub fn choose_settings(&self, new: Vec<(String, Option<Choice>)>) -> Result<Vec<(String, Option<Choice>)>, String> {
        let mut before = vec![];
        self.choose(|c| before = put_settings(c, new))?;
        Ok(before)
    }

    /// The user's file has decided about these. They must not come back when it says once more what it said before.
    pub fn forget(&self, loaded: &Loaded) {
        if loaded.over.is_empty() {
            return;
        }
        let forgotten = self.choose(|c| {
            for name in &loaded.over {
                // Unless there is a newer one since it was read.
                let over = |choice: &Choice| !keys::same(choice.instead_of.as_ref(), loaded.in_file.get(name));
                if c.settings.get(name).is_some_and(over) {
                    c.settings.remove(name);
                }
            }
        });
        if let Err(e) = forgotten {
            crate::complain(e);
        }
    }

    /// For a backup that comes back: settings and aliases in one write, all of them or none. `aliases` take the place of all that the user made with the
    /// command, and None leaves those. `coming`: themes whose files change at the same time. `write`: as in `choose_with`.
    ///
    /// Each value has to fit as if it had been typed, and what is `never_restored` fails the whole call. `instead_of` has to be what config.toml says on
    /// this computer (`Loaded::in_file`), or the value doesn't count.
    pub fn choose_all(
        &self,
        mut settings: Vec<(String, Option<Choice>)>,
        aliases: Option<BTreeMap<String, String>>,
        coming: Vec<Theme>,
        write: impl FnOnce(&Changed, Option<New>) -> Result<(), String>,
    ) -> Result<Changed, String> {
        // The names don't depend on what is around.
        let mut themes = [self.read(&Around::default()).themes, coming].concat();
        following(&mut themes, &Around::default());
        let mut names = BTreeSet::new();
        for (name, choice) in &mut settings {
            if keys::find(name).is_none() && !name.starts_with("searches.") {
                return Err(format!("there is no setting “{}”", short(name)));
            }
            if keys::never_restored(name) {
                return Err(format!("“{name}” never comes back by itself: only you can switch it on"));
            }
            if !names.insert(name.clone()) || names.len() > MOST_SETTINGS {
                return Err("there are too many settings in it, or one of them twice".into());
            }
            if let Some(Choice { value, .. }) = choice {
                let written = value.to_string();
                *value = check(name, value.take(), &themes, &written)?;
            }
        }
        for (name, line) in aliases.iter().flatten() {
            // As if they had been typed: a line can't have these signs, and nobody would see them.
            if name.len() > 100 || line.len() > 10_000 || format!("{name}{line}").contains(char::is_control) {
                return Err(format!("the alias “{}” is too long, or has signs in it that can't be seen", short(name)));
            }
            parse::alias(name, line)?;
        }
        if aliases.as_ref().is_some_and(|all| all.len() > MOST_ALIASES) {
            return Err(format!("there are more than {MOST_ALIASES} aliases"));
        }
        let change = |c: &mut Chosen| {
            let mut changed = Changed::default();
            for (name, new) in settings {
                let old = c.settings.get(&name).cloned();
                changed.settings.insert(name, [old, new]);
            }
            if let Some(new) = &aliases {
                let names: BTreeSet<&String> = c.aliases.keys().chain(new.keys()).collect();
                let both = names.into_iter().map(|n| (n.clone(), [c.aliases.get(n).cloned(), new.get(n).cloned()]));
                changed.aliases = both.collect();
            }
            changed.settings.retain(|_, [old, new]| old != new);
            changed.aliases.retain(|_, [old, new]| old != new);
            changed
        };
        self.choose_with(change, write)
    }

    /// The way back from `choose_all`, or from this. Nothing is checked: it was here before. The answer is what is different now, and what stays as it
    /// is, because the user has changed it since (`undo::Next`).
    pub fn choose_back(
        &self,
        changed: &Changed,
        keep: &Keep,
        write: impl FnOnce(&Changed, Option<New>) -> Result<(), String>,
    ) -> Result<(Changed, Vec<String>), String> {
        fn back<T: Clone + PartialEq>(
            now: &BTreeMap<String, T>,
            changed: &BTreeMap<String, [Option<T>; 2]>,
            keep: &Keep,
            stay: &mut Vec<String>,
        ) -> BTreeMap<String, [Option<T>; 2]> {
            let mut all = BTreeMap::new();
            for (name, [old, new]) in changed {
                let now = now.get(name).cloned();
                match undo::next(keep, &now, old, new) {
                    undo::Next::Same => {}
                    undo::Next::Stays => stay.push(name.clone()),
                    undo::Next::Back => drop(all.insert(name.clone(), [now, old.clone()])),
                }
            }
            all
        }
        let mut stay = vec![];
        let change = |c: &mut Chosen| Changed {
            settings: back(&c.settings, &changed.settings, keep, &mut stay),
            aliases: back(&c.aliases, &changed.aliases, keep, &mut stay),
        };
        let done = self.choose_with(change, write)?;
        Ok((done, stay))
    }

    /// None: remove it. The answer is what it was before.
    pub fn choose_alias(&self, name: &str, line: Option<&str>) -> Result<Option<String>, String> {
        let mut before = None;
        self.choose(|c| {
            before = match line {
                Some(line) => c.aliases.insert(name.into(), line.into()),
                None => c.aliases.remove(name),
            }
        })?;
        Ok(before)
    }

    /// Kept, so that after a restart the same mistake replaces what the log says about it.
    pub fn notice(&self) -> Option<EntryId> {
        self.chosen().notice
    }
    pub fn set_notice(&self, id: Option<EntryId>) -> Result<(), String> {
        self.choose(|c| c.notice = id)
    }
}

/// The answer is what was there before, in the order for the way back.
/// The file as it will be.
fn text(chosen: &mut Chosen) -> String {
    chosen.theme = chosen.settings.get("theme").and_then(|c| {
        let text = |v: &Value| v.as_str().map(String::from);
        Some(ChosenTheme { name: text(&c.value)?, instead_of: c.instead_of.as_ref().and_then(text) })
    });
    serde_json::to_string_pretty(chosen).expect("plain data")
}

fn put<T: Clone>(all: &mut BTreeMap<String, T>, name: &str, new: &Option<T>) {
    match new {
        Some(new) => drop(all.insert(name.into(), new.clone())),
        None => drop(all.remove(name)),
    }
}

fn put_settings(chosen: &mut Chosen, new: Vec<(String, Option<Choice>)>) -> Vec<(String, Option<Choice>)> {
    let mut put = |(name, choice): (String, Option<Choice>)| {
        let old = match choice {
            Some(choice) => chosen.settings.insert(name.clone(), choice),
            None => chosen.settings.remove(&name),
        };
        (name, old)
    };
    let mut before: Vec<_> = new.into_iter().map(&mut put).collect();
    before.reverse();
    before
}

fn read(path: &Path, problems: &mut Vec<String>) -> Option<String> {
    let problem = match paths::read(path, LARGEST) {
        Ok(text) => return Some(text),
        // No settings are fine, but a link that leads nowhere isn't.
        Err(e) if e.kind() == ErrorKind::NotFound && fs::symlink_metadata(path).is_err() => return None,
        Err(e) if e.kind() == ErrorKind::NotFound => "is a link to a file that doesn't exist".into(),
        Err(e) if e.kind() == ErrorKind::InvalidData => "isn't UTF-8 text".into(),
        Err(e) => format!("can't be read: {e}"),
    };
    problems.push(format!("{} {problem}", clean(&paths::short(path))));
    None
}

/// The table of searches, whose names the user makes up.
pub const SEARCHES: &str = "searches";

/// A value for this setting as it is kept, or what is wrong with it. `written`: for that sentence.
pub fn check(name: &str, value: Value, themes: &[Theme], written: &str) -> Result<Value, String> {
    if let Some(search) = name.strip_prefix("searches.") {
        return check_search(search, value, search, written);
    }
    keys::find(name).ok_or_else(|| format!("there is no setting “{}”", short(name)))?.check(value, themes, name, written)
}

/// What it is as long as nobody says anything else.
pub fn default(name: &str) -> Option<Value> {
    match name.strip_prefix("searches.") {
        // Without an address it isn't there.
        Some(search) => Some(crate::config::SEARCHES.iter().find(|s| s.0 == search).map_or("", |s| s.1).into()),
        None => keys::find(name).map(Key::default),
    }
}

fn check_search(search: &str, value: Value, called: &str, written: &str) -> Result<Value, String> {
    if crate::config::ALWAYS_ON.contains(&search) {
        return Err(format!("“{search}” is a command that is always there, so no search can have this name"));
    }
    if !keys::word(search) || search.len() > 40 {
        return Err(format!("“{}” can't be the name of a search: use one word without $ = | & \\ and quotes", short(search)));
    }
    match value {
        Value::String(address) if keys::web(&address) => Ok(address.into()),
        _ => Err(format!(
            "“{called}” must be an address such as \"https://example.org/?q=%s\" with one %s for the words, or \"\" for none, not {}",
            short(written)
        )),
    }
}

impl Loaded {
    /// `value` as it came out of `check`.
    fn put(&mut self, name: &str, value: &Value) {
        if let Some(key) = keys::find(name) {
            key.put(&mut self.config, &self.themes, value);
        } else if let (Some(search), Some(address)) = (name.strip_prefix("searches."), value.as_str()) {
            match address {
                "" => drop(self.config.searches.remove(search)),
                address => drop(self.config.searches.insert(search.into(), address.into())),
            }
        }
    }

    /// The files say something about this setting that nobody understands. If it is one that the user has to switch on, it is off, whatever another
    /// file or the page says.
    fn doubt(&mut self, key: &'static Key) {
        if let Some(off) = key.off() {
            key.put(&mut self.config, &self.themes, &off);
            self.in_file.remove(key.name);
            self.doubtful.insert(key.name);
        }
    }
}

/// One TOML file and its mistakes.
struct File<'a> {
    name: String,
    text: &'a str,
    /// Lines with a mistake. One message for each is enough.
    lines: Vec<usize>,
    problems: &'a mut Vec<String>,
}

type Spanned<T> = toml::Spanned<T>;

impl<'a> File<'a> {
    fn parse(name: String, text: &'a str, problems: &'a mut Vec<String>) -> (File<'a>, DeTable<'a>) {
        let mut file = File { name, text, lines: vec![], problems };
        let (table, errors) = DeTable::parse_recoverable(text);
        for e in errors {
            file.problem(e.span().unwrap_or(0..0), format!("this isn't valid TOML: {}", e.message()));
        }
        (file, table.into_inner())
    }

    fn problem(&mut self, at: Range<usize>, text: String) {
        let line = 1 + self.text.as_bytes()[..at.start.min(self.text.len())].iter().filter(|b| **b == b'\n').count();
        if !self.lines.contains(&line) {
            self.lines.push(line);
            self.problems.push(format!("{}, line {line}: {text}", self.name));
        }
    }

    fn unknown(&mut self, key: &Spanned<std::borrow::Cow<str>>, within: &str, known: &[&str]) {
        let name: &str = key.get_ref();
        let hint = match parse::closest(name, known.iter().copied()) {
            Some(k) => format!("Did you mean “{k}”?"),
            None => format!("There are: {}", known.join(", ")),
        };
        self.problem(key.span(), format!("“{name}” isn't a setting{within}. {hint}"));
    }

    fn written(&self, value: &Spanned<DeValue>) -> &'a str {
        self.text.get(value.span()).unwrap_or_default()
    }

    fn wrong(&mut self, key: &str, value: &Spanned<DeValue>, expected: &str) {
        self.problem(value.span(), format!("“{key}” must be {expected}, not {}", short(self.written(value))));
    }

    fn table<'v, 't>(&mut self, key: &str, value: &'v Spanned<DeValue<'t>>) -> Option<&'v DeTable<'t>> {
        if let DeValue::Table(t) = value.get_ref() {
            return Some(t);
        }
        // Not what is there instead: it may be the address of a calendar, with a key in it.
        self.problem(value.span(), format!("“{key}” must be a table: [{key}]"));
        None
    }

    fn text(&mut self, key: &str, value: &Spanned<DeValue>, expected: &str) -> Option<String> {
        if let DeValue::String(s) = value.get_ref() {
            return Some(s.to_string());
        }
        self.wrong(key, value, expected);
        None
    }
}

/// Null for what none of our settings can be.
fn json(value: &DeValue) -> Value {
    let plain = |value: &DeValue| match value {
        DeValue::String(s) => s.as_ref().into(),
        DeValue::Boolean(b) => (*b).into(),
        DeValue::Integer(i) => i64::from_str_radix(i.as_str(), i.radix()).map_or(Value::Null, Value::from),
        DeValue::Float(f) => f.as_str().parse::<f64>().map_or(Value::Null, Value::from),
        _ => Value::Null,
    };
    match value {
        DeValue::Array(all) => all.iter().map(|v| plain(v.get_ref())).collect(),
        value => plain(value),
    }
}

/// In the order of the file, so that mistakes are too.
fn entries<'v, 't>(table: &'v DeTable<'t>) -> Vec<(&'v Spanned<std::borrow::Cow<'t, str>>, &'v Spanned<DeValue<'t>>)> {
    let mut all: Vec<_> = table.iter().collect();
    all.sort_by_key(|(k, _)| k.span().start);
    all
}

fn read_config(name: String, text: &str, out: &mut Loaded) {
    let mut problems = std::mem::take(&mut out.problems);
    let before = problems.len();
    let (mut file, table) = File::parse(name, text, &mut problems);
    let broken = file.problems.len() > before;
    for (key, value) in entries(&table) {
        let name: &str = key.get_ref();
        let within = keys::within(name);
        if let Some(key) = keys::find(name) {
            read_key(key, name, value, &mut file, out);
        } else if name == "aliases" {
            let Some(table) = file.table(name, value) else { continue };
            for (key, value) in entries(table) {
                let Some(line) = file.text(key.get_ref(), value, "a line in quotes") else { continue };
                match parse::alias(key.get_ref(), &line) {
                    Ok(()) => drop(out.config.aliases.insert(key.get_ref().to_string(), line)),
                    Err(e) => file.problem(key.span(), e),
                }
            }
        } else if name == SEARCHES {
            let Some(table) = file.table(name, value) else { continue };
            for (key, value) in entries(table) {
                match check_search(key.get_ref(), json(value.get_ref()), key.get_ref(), file.written(value)) {
                    Ok(address) => {
                        let name = format!("{SEARCHES}.{}", key.get_ref());
                        out.put(&name, &address);
                        out.in_file.insert(name, address);
                    }
                    Err(e) => file.problem(value.span(), e),
                }
            }
        } else if !within.is_empty() {
            let all = || keys::all().filter(|k| k.name.split_once('.').is_some_and(|(table, _)| table == name));
            let Some(table) = file.table(name, value) else {
                all().for_each(|key| out.doubt(key)); // “notifications = false”
                continue;
            };
            for (word, value) in entries(table) {
                match all().find(|k| k.name.split_once('.').is_some_and(|(_, last)| last == word.get_ref())) {
                    Some(key) => read_key(key, word.get_ref(), value, &mut file, out),
                    None => file.unknown(word, &format!(" of [{name}]"), &within),
                }
            }
        } else if !keys::gone(name) {
            file.unknown(key, "", &keys::top());
        }
    }
    // Parts of a broken file are lost. What one of them may have been about is off.
    if broken {
        keys::all().filter(|k| text.contains(k.name.split('.').next().unwrap_or(k.name))).for_each(|k| out.doubt(k));
    }
    out.problems = problems;
}

fn read_key(key: &'static Key, called: &str, value: &Spanned<DeValue>, file: &mut File, out: &mut Loaded) {
    match key.check(json(value.get_ref()), &out.themes, called, file.written(value)) {
        Ok(value) => {
            out.put(key.name, &value);
            out.doubtful.remove(key.name);
            out.in_file.insert(key.name.into(), value);
        }
        Err(e) => {
            file.problem(value.span(), e);
            out.doubt(key);
        }
    }
}

fn read_themes(folder: &Path, out: &mut Loaded) {
    let mut files: Vec<PathBuf> = fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path()).collect();
    files.retain(|f| f.extension().is_some_and(|e| e == "toml") && !f.file_name().is_some_and(|n| n.as_encoded_bytes().starts_with(b".")));
    files.sort();
    for path in files {
        let Some(text) = read(&path, &mut out.problems) else { continue };
        // It is shown in many places, also in a terminal.
        let name = clean(&path.file_stem().unwrap_or_default().to_string_lossy());
        if name.is_empty() {
            continue;
        }
        if name.contains(char::is_whitespace) {
            out.problems.push(format!("{THEMES}/{name}.toml: the name of a theme can't have spaces"));
            continue;
        }
        let theme = read_theme(name, &text, out);
        match out.themes.iter_mut().find(|t| t.name == theme.name) {
            Some(old) => *old = theme,
            None => out.themes.push(theme),
        }
    }
}

/// A theme starts from another one, `base`, and changes some of its colours. Without a base it should name them all.
fn read_theme(name: String, text: &str, out: &mut Loaded) -> Theme {
    let Loaded { themes, problems, .. } = out;
    let (mut file, table) = File::parse(format!("{THEMES}/{name}.toml"), text, problems);
    let value = |key: &str| table.iter().find(|(k, _)| k.get_ref() == key).map(|(_, v)| v);
    let light = match value("light").map(|v| (v, v.get_ref())) {
        Some((_, DeValue::Boolean(b))) => Some(*b),
        Some((v, _)) => {
            file.wrong("light", v, "true or false");
            None
        }
        None => None,
    };
    let mut base = None;
    if let Some(v) = value("base")
        && let Some(b) = file.text("base", v, "the name of a theme")
    {
        base = themes.iter().find(|t| t.name == b).cloned();
        if base.is_none() {
            file.problem(v.span(), format!("there is no theme “{}” to start from", short(&b)));
        }
    }
    let whole = base.is_some() || value("base").is_some();
    let start = if light == Some(true) { "gruvbox-light" } else { "gruvbox" };
    let mut theme = base.unwrap_or_else(|| Theme::built_in().into_iter().find(|t| t.name == start).expect("built in"));
    theme.name = name;
    theme.light = light.unwrap_or(theme.light);
    let mut missing = Theme::COLOURS.to_vec();
    for (key, value) in entries(&table) {
        let name: &str = key.get_ref();
        if let Some(colour) = theme.colour(name) {
            missing.retain(|m| *m != name);
            let read = if let DeValue::String(s) = value.get_ref() { hex(s) } else { None };
            match read {
                Some(c) => *colour = c,
                None => file.wrong(name, value, "a colour such as \"#8ec07c\""),
            }
        } else if !["light", "base"].contains(&name) {
            let known: Vec<&str> = Theme::COLOURS.into_iter().chain(["light", "base"]).collect();
            file.unknown(key, " of a theme", &known);
        }
    }
    if !whole && !missing.is_empty() {
        let text =
            format!("{}: {} missing, so {start} fills in. `base = \"nord\"` starts from another theme", file.name, missing.join(", "));
        file.problems.push(text);
    }
    // An error or a question of the launcher has to be readable in any theme.
    if let Some(moved) = theme.make_readable(&readable::THEIRS) {
        file.problems.push(format!("{}: {moved}", file.name));
    }
    if light == Some(!theme.is_light()) {
        let (is, other) = if theme.is_light() { ("light", "dark") } else { ("dark", "light") };
        file.problems.push(format!(
            "{}: “light” says that it is a {other} theme, but its colours are those of a {is} one, so that counts",
            file.name
        ));
    }
    theme.light = theme.is_light();
    theme
}

fn hex(text: &str) -> Option<u32> {
    let digits = text.strip_prefix('#')?;
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match digits.len() {
        6 => u32::from_str_radix(digits, 16).ok(),
        3 => u32::from_str_radix(&digits.chars().flat_map(|c| [c, c]).collect::<String>(), 16).ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::OnBattery;
    use crate::testing::Folder;

    struct Place(Folder);
    impl Place {
        fn new() -> Place {
            Place(Folder::new())
        }
        fn write(&self, name: &str, text: &str) {
            let path = self.0.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        fn settings(&self) -> Settings {
            Settings::new(vec![self.0.0.join("system"), self.0.0.join("user")], self.0.0.join("state"))
        }
        fn read(&self, text: &str) -> Loaded {
            self.write("user/config.toml", text);
            self.settings().read(&Around::default())
        }
    }

    fn nothing_set() -> Loaded {
        let mut out = Loaded { themes: Theme::built_in(), ..Loaded::default() };
        following(&mut out.themes, &Around::default());
        out
    }

    #[test]
    fn everything_set() {
        let p = Place::new();
        assert_eq!(p.settings().read(&Around::default()), nothing_set());
        p.write("system/config.toml", "theme = 'nord'\nresults = 5\naliases.a = 'x'\naliases.b = 'y'");
        let l = p.read(
            "theme = \"mine\"\nglass = 1\nterminal = \"foot -e 'a b'\"\n[aliases]\ngs = \"$ git status | cat 'x\"\nb = 'z && y'\n\
             [wallpaper]\nmax_fps = 30\nbattery = \"slow\"\nidle = 0",
        );
        assert_eq!(l.problems.len(), 1, "{:?}", l.problems);
        assert!(l.problems[0].starts_with("config.toml, line 1: there is no theme “mine”. There are: gruvbox, nord, rose-pine, "));
        let c = l.config;
        assert_eq!((c.theme.name.as_str(), c.glass, c.results, c.terminal.join("+").as_str()), ("nord", 1.0, 5, "foot+-e+a b"));
        assert_eq!(format!("{:?}", c.aliases), r#"{"a": "x", "b": "z && y", "gs": "$ git status | cat 'x"}"#);
        assert_eq!((c.wallpaper.max_fps, c.wallpaper.battery, c.wallpaper.idle), (30, OnBattery::Slow, 0));
        assert_eq!(p.read("terminal = ['foot', '-e']").config.terminal, ["foot", "-e"]);
        assert!(p.read("clipboard = true").config.clipboard && p.read("clipboard = 1").problems[0].contains("true or false, not 1"));
        let folders = |text: &str| p.read(&format!("[files]\nfolders = {text}")).config.files.folders;
        assert_eq!(folders("['~', '~/A b', '/data']").unwrap(), ["~", "~/A b", "/data"]);
        assert_eq!((folders("[]"), p.read("[files]").config.files.folders), (Some(vec![]), None));
        for wrong in ["'~/A'", "['A']", "['~/A', 1]", "['~other/A']", "['']"] {
            assert_eq!(folders(wrong), None);
            assert!(p.settings().read(&Around::default()).problems[0].contains("line 2: “folders” must be a list of folders"), "{wrong}");
        }
        for (address, fine) in [
            ("", true),
            ("https://a.example/find?q=%s&l=en", true),
            ("http://a.example/?q=%s", false),
            ("https://a.example/", false),
            ("https://a.example/?q=%s%s", false),
            ("https://a.example/?q=%s x", false),
            ("https://a.example/?q=%s\\u0007", false),
        ] {
            let l = p.read(&format!("web_search = \"{address}\""));
            assert_eq!((l.problems.is_empty(), l.config.web_search == address), (fine, fine), "{address} {:?}", l.problems);
        }
        // Whoever wants them off and makes a mistake gets them off.
        assert!(p.read("plugins = true").config.plugins && p.read("").config.plugins && !p.read("plugins = false").config.plugins);
        for wrong in ["'true'", "1", "'on'", "[true]"] {
            let l = p.read(&format!("plugins = {wrong}"));
            assert!(!l.config.plugins && l.problems[0].contains("true or false"), "{wrong} {:?}", l.problems);
        }
        // Nor does a file whose words about them may be lost, whatever another file or the start says.
        for broken in ["plugins = flase", "plugins = true\nplugins = false", "glass = \nplugins = true", "plugins: false"] {
            let mut l = Loaded { themes: Theme::built_in(), ..Loaded::default() };
            l.config.plugins = true;
            read_config("a.toml".into(), broken, &mut l);
            assert!(!l.config.plugins && !l.problems.is_empty(), "{broken} {:?}", l.problems);
        }
    }

    /// One right and some wrong values for each setting. A new one that isn't here fails the test.
    #[test]
    fn every_setting() {
        let (p, mut tested) = (Place::new(), 0);
        for (name, right, wrong) in [
            ("theme", "'nord'", &["'none'", "1"][..]),
            ("glass", "0.5", &["1.1", "-0.1", "nan", "'x'"]),
            ("font.mono", "'Fira Code'", &["1", "' '", "\"a\\u0007\""]),
            ("font.sans", "'Inter'", &["['Inter']"]),
            ("font.size", "1.25", &["0.5", "1.6", "inf"]),
            ("results", "20", &["0", "51", "2.5", "'8'"]),
            ("web_search", "'https://a.example/?q=%s'", &["'http://a.example/?q=%s'", "'altavista'", "false"]),
            ("files.folders", "['~/A b']", &["'~/A'", "['A']", "[['/a']]"]),
            ("commands_off", "['maps']", &["'maps'", "['a b']", "['$']"]),
            ("wallpaper.max_fps", "30", &["0", "2e3"]),
            ("wallpaper.battery", "'slow'", &["'Slow'", "false"]),
            ("wallpaper.idle", "60", &["-1"]),
            (
                "calendar.sources",
                "['~/a.ics', 'https://a.example/x.ics']",
                &["['a.ics']", "['http://a.example/x']", "['https://a b']", "'~/a.ics'"],
            ),
            ("calendar.days", "7", &["0", "1000"]),
            ("plugins", "false", &["'true'", "1"]),
            ("catalogues", "['https://a.example/list']", &["['~/list']", "true"]),
            ("clipboard", "true", &["1", "'on'"]),
            ("notifications.log", "true", &["'true'", "1"]),
            ("notifications.disk", "true", &["'true'", "1"]),
            ("window.apps", "'used'", &["'on'", "true"]),
            ("window.lines", "'log'", &["'off'", "['log']"]),
            ("window.lines_off", "['cricket']", &["'cricket'", "['']"]),
            ("window.log", "'last'", &["'none'", "false"]),
            ("window.keys", "false", &["'false'"]),
            ("window.hints", "true", &["1"]),
            ("window.width", "1000", &["100", "9000", "840.5", "'wide'"]),
            ("window.place", "'top'", &["'left'"]),
            ("window.hide", "['windows', 'web']", &["['answers']", "['files']", "'windows'"]),
            ("window.order", "['windows', 'apps']", &["['web']", "['x']"]),
            ("notifications.mute", "['org.a.Chat']", &["'org.a.Chat'", "['']"]),
            ("screen_time.on", "true", &["'true'", "1"]),
            ("screen_time.limit", "120", &["-1", "1441"]),
            ("codes", "true", &["'true'", "{ on = true }"]),
            ("backup.folder", "'~/Backups'", &["'Backups'", "['/a']", "'../a'"]),
            ("backup.every", "'daily'", &["'hourly'", "true", "1"]),
            ("backup.keep", "9", &["0"]),
            ("backup.log", "false", &["1"]),
            ("terminal", "'foot -e'", &["1", "'\"'", "['foot', 1]"]),
        ] {
            let key = keys::find(name).unwrap();
            let l = p.read(&format!("{name} = {right}"));
            let (mut config, now) = (l.config.clone(), l.in_file[name].clone());
            assert!(l.problems.is_empty() && key.get(&mut config) != key.default(), "{name}: {:?}", l.problems);
            assert!(keys::same(Some(&key.get(&mut config)), Some(&now)), "{name}");
            // The value goes through the file of what was chosen and comes back.
            let s = p.settings();
            s.choose_settings(vec![(name.into(), Some(Choice { value: now, instead_of: None }))]).unwrap();
            assert_eq!(p.read("").config, l.config, "{name}");
            for wrong in wrong {
                let l = p.read(&format!("# first\n{name} = {wrong}"));
                assert!(l.problems.len() == 1 && l.problems[0].starts_with("config.toml, line 2: "), "{name} = {wrong}: {:?}", l.problems);
                // Neither the value nor what was chosen before counts for something that has to be switched on.
                let expected = if key.care == keys::Care::Off { key.off().unwrap() } else { key.get(&mut p.read("").config) };
                assert_eq!(key.get(&mut l.config.clone()), expected, "{name} = {wrong}");
            }
            s.choose_settings(vec![(name.into(), None)]).unwrap();
            tested += 1;
        }
        assert_eq!(keys::all().count(), tested, "a setting is missing in this test");
    }

    /// “config window.order + …” shows one, and it has to be one that can be typed.
    #[test]
    fn the_example_of_a_list_fits() {
        for key in keys::all().filter(|k| matches!(k.kind, keys::Kind::List(_))) {
            key.check(Value::from(vec![key.example()]), &[], key.name, key.example()).unwrap();
        }
    }

    #[test]
    fn off_until_switched_on() {
        let p = Place::new();
        p.write(
            "system/config.toml",
            "clipboard = true\ncodes = true\n[notifications]\nlog = true\ndisk = true\n[calendar]\nsources = ['/a']",
        );
        let all = |l: &Loaded| {
            let c = &l.config;
            [c.clipboard, c.codes, c.notifications.log, c.notifications.disk, !c.calendar.sources.is_empty()]
        };
        assert_eq!(all(&p.read("")), [true; 5]);
        assert_eq!(all(&p.read("clipboard = 'no'\ncodes = 0\nnotifications = false\ncalendar.sources = false")), [false; 5]);
        // A file that is broken may have said it in the part that is lost.
        assert_eq!(all(&p.read("clipboard = \n[notifications\nlog = false")), [false, true, false, false, true]);
        fs::write(p.0.0.join("user/config.toml"), b"\xff").unwrap();
        assert_eq!(all(&p.settings().read(&Around::default())), [false; 5]);
        // A calendar's address may have a key in it, and problems go into the log.
        for text in
            ["calendar = 'https://a.example/key'", "[calendar]\nsources = 'https://a.example/key'", "calendar.sources = ['https://k ey']"]
        {
            let l = p.read(text);
            assert!(l.problems.len() == 1 && !l.problems[0].contains("//a.") && !l.problems[0].contains("k ey"), "{:?}", l.problems);
        }
        let sources = keys::find("calendar.sources").unwrap();
        let shown = sources.shown(&serde_json::json!(["~/a", "https://me:pass@a.example/key.ics", "https://a.example"]));
        assert_eq!(shown, "~/a, https://a.example/…, https://a.example");
    }

    #[test]
    fn own_searches() {
        let l = Place::new().read(
            "web_search = 'Brave'\n[searches]\ngh = 'https://github.com/search?q=%s'\nyt = ''\n'a b' = 'https://a.example/%s'\nx = 'https://a.example'\nn = 1",
        );
        assert_eq!(l.config.searches.keys().collect::<Vec<_>>(), ["gh", "maps", "wiki"]);
        assert_eq!((l.config.web_search.as_str(), l.problems.len()), ("https://search.brave.com/search?q=%s", 3), "{:?}", l.problems);
        assert!(
            l.problems[0].contains("line 5: “a b” can't be the name of a search")
                && l.problems[1].contains("line 6: “x” must be an address")
        );
        assert!(crate::config::SEARCHES.iter().all(|(name, address)| keys::word(name) && keys::web(address)));
    }

    #[test]
    fn all_or_nothing() {
        let p = Place::new();
        let s = p.settings();
        let choice = |value: Value| Some(Choice { value, instead_of: None });
        let of = |all: &[(&str, &str)]| Some(all.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<BTreeMap<_, _>>());
        let save = |_: &Changed, new: Option<New>| new.map_or(Ok(()), |n| fs::write(n.file, n.text).map_err(|e| e.to_string()));
        s.choose_alias("a", Some("help")).unwrap();
        s.choose_settings(vec![("glass".into(), choice(0.3.into()))]).unwrap();
        let first = s.read(&Around::default());
        // What doesn't fit, in the company of something that does.
        for (name, value, alias, part) in [
            ("results", Value::from(500), ("b", "help"), "from 1 to 50"),
            ("nonsense", 1.into(), ("b", "help"), "no setting"),
            ("clipboard", true.into(), ("b", "help"), "only you"),
            ("results", 9.into(), ("b b", "help"), "can't be the name"),
            ("results", 9.into(), ("b", "help \u{1b}[2J"), "can't be seen"),
            ("glass", 0.5.into(), ("b", "help"), "twice"),
        ] {
            let settings = vec![("glass".into(), choice(0.9.into())), (name.into(), choice(value))];
            let e = s.choose_all(settings, of(&[("c", "help"), alias]), vec![], save).unwrap_err();
            assert!(e.contains(part), "{name}: {e}");
            assert_eq!(s.read(&Around::default()), first, "{name}");
        }
        assert!(s.choose_all(vec![("plugins".into(), None)], None, vec![], save).is_err());
        // Everything at once, and back again.
        let settings = vec![
            ("glass".into(), None),
            ("web_search".into(), choice("brave".into())),
            ("searches.gh".into(), choice("https://a.example/%s".into())),
        ];
        assert_eq!(
            s.choose_all(settings.clone(), of(&[("b", "$ ls")]), vec![], |_, _| Err("the disk is full".into())).unwrap_err(),
            "the disk is full"
        );
        assert_eq!(s.read(&Around::default()), first);
        let changed = s.choose_all(settings, of(&[("b", "$ ls")]), vec![], save).unwrap();
        let l = s.read(&Around::default());
        assert_eq!((l.config.glass, l.config.web_search.contains("brave"), l.config.searches.len()), (0.14, true, 4));
        assert_eq!(l.own_aliases, of(&[("b", "$ ls")]).unwrap());
        let after = s.read(&Around::default());
        let user = Keep::default();
        let (again, stay) = s.choose_back(&changed, &user, save).unwrap();
        assert_eq!((s.read(&Around::default()), stay.len()), (first.clone(), 0));
        // It is there already.
        assert_eq!(
            s.choose_back(&changed, &user, |_, new| if new.is_some() { Err("nothing to write".into()) } else { Ok(()) }).unwrap(),
            (Changed::default(), vec![])
        );
        s.choose_back(&again, &user, save).unwrap();
        assert_eq!(s.read(&Around::default()), after);
        // What was new and the user has changed since stays. What was replaced comes back in any case.
        s.choose_alias("b", Some("$ ls -l")).unwrap();
        s.choose_settings(vec![("glass".into(), choice(0.7.into())), ("searches.gh".into(), choice("https://b.example/%s".into()))])
            .unwrap();
        // After a crash nobody could go back from that, so there both stay.
        let (done, stay) = s.choose_back(&changed, &Keep::nothing(Path::new("nowhere")), save).unwrap();
        assert_eq!((done.settings.len(), stay), (1, ["glass", "searches.gh", "b"].map(String::from).into()));
        assert_eq!(s.read(&Around::default()).config.glass, 0.7);
        let (_, stay) = s.choose_back(&changed, &user, save).unwrap();
        assert_eq!(stay, ["searches.gh", "b"]);
        let l = s.read(&Around::default());
        assert_eq!(
            (l.config.glass, l.config.searches["gh"].as_str(), l.config.web_search),
            (0.3, "https://b.example/%s", first.config.web_search)
        );
        assert_eq!(l.own_aliases, of(&[("a", "help"), ("b", "$ ls -l")]).unwrap());
        // Every setting is one of three kinds for the backup.
        let count = |f: fn(&str) -> bool| keys::all().filter(|k| f(k.name)).count();
        assert_eq!((count(keys::careful), count(keys::never_restored)), (8, 8));
        for name in ["plugins", "clipboard", "catalogues", "notifications.mute", "screen_time.on", "codes", "from the future"] {
            assert!(keys::never_restored(name) && !keys::careful(name), "{name}");
        }
        assert!(!keys::never_restored("aliases") && !keys::never_restored("searches.x") && !keys::never_restored("theme"));
    }

    #[test]
    fn mistakes_leave_the_rest() {
        let l = Place::new().read(
            "glas = 0.5\nglass = 'lots'\nresults = 7\n\nresults = 9\n[aliases]\n\"a b\" = 'x'\nok = 'y'\nbad = 'y |'\nn = 3\n\
             [wallpaper]\nidle = -1\nbattery = 'none'\nmax_fps = 0x1e\nfps = 3\n[more]\nx = 1\n",
        );
        let c = &l.config;
        assert_eq!(
            (c.glass, c.results, c.wallpaper.idle, c.wallpaper.max_fps, c.aliases.len()),
            (0.14, 7, 300, 30, 1),
            "{:#?}",
            l.problems
        );
        let expected = [
            (1, "“glas” isn't a setting. Did you mean “glass”?"),
            (2, "“glass” must be a number from 0 to 1, not 'lots'"),
            (5, "valid TOML"),
            (7, "“a b” can't be the name"),
            (9, "after the last “|”"),
            (10, "“n” must be a line in quotes, not 3"),
            (12, "“idle” must be"),
            (13, "\"still\", \"slow\" or \"full\", not 'none'"),
            (15, "“fps” isn't a setting of [wallpaper]"),
            (16, "“more” isn't a setting"),
        ];
        for (line, text) in expected {
            let start = format!("config.toml, line {line}: ");
            assert!(l.problems.iter().any(|p| p.starts_with(&start) && p.contains(text)), "{line} {text}: {:#?}", l.problems);
        }
        assert_eq!(l.problems.len(), expected.len(), "{:#?}", l.problems);
    }

    #[test]
    fn files_that_cant_be_read() {
        let p = Place::new();
        fs::create_dir_all(p.0.0.join("user/themes")).unwrap();
        std::os::unix::fs::symlink("/nowhere/config.toml", p.0.0.join("user/config.toml")).unwrap();
        fs::create_dir_all(p.0.0.join("system/config.toml")).unwrap();
        fs::write(p.0.0.join("user/themes/x.toml"), b"\xff\xfe").unwrap();
        let l = p.settings().read(&Around::default());
        // Nobody knows what it says about plugins, so they stay off.
        assert_eq!((l.config, l.problems.len()), (Config { plugins: false, ..Config::default() }, 3), "{:?}", l.problems);
        assert!(l.problems[0].contains("UTF-8") && l.problems[2].contains("doesn't exist"));
        // Whatever is in the file, reading it ends without a panic.
        let pieces = [
            "[", "]", "=", "\"", "'", "\"\"\"", "\n", "theme", "glass", "aliases", "wallpaper", ".", "1", "{", "}", ",", "#", "é", "\\u",
            "\r", "nord", " ",
        ];
        let mut seed = 5u64;
        for _ in 0..20_000 {
            let mut text = String::new();
            for _ in 0..12 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                text.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
            }
            let mut out = Loaded { themes: Theme::built_in(), ..Loaded::default() };
            read_config(FILE.into(), &text, &mut out);
            read_theme("x".into(), &text, &mut out);
        }
    }

    #[test]
    fn own_themes() {
        let p = Place::new();
        p.write("user/themes/dusk.toml", "base = 'nord'\naccent = '#f0a'\nbg = '#zz0000'\nwarm = '#ffffff'");
        p.write("user/themes/paper.toml", "light = true\nbg = '#FFFFFF'");
        p.write("user/themes/readme.txt", "no theme");
        let l = p.read("theme = 'dusk'");
        let nord = Theme::built_in().remove(2);
        assert_eq!(l.config.theme, Theme { name: "dusk".into(), accent: 0xff00aa, ..nord });
        let paper = l.themes.iter().find(|t| t.name == "paper").unwrap();
        assert_eq!((paper.light, paper.bg, paper.fg), (true, 0xffffff, Theme::built_in()[1].fg));
        assert_eq!(l.problems.len(), 3, "{:?}", l.problems);
        assert!(l.problems[0].starts_with("themes/dusk.toml, line 3: “bg” must be a colour such as \"#8ec07c\", not '#zz0000'"));
        assert!(l.problems[1].contains("line 4: “warm” isn't") && l.problems[2].contains("surface, fg, dim"));
    }

    #[test]
    fn files_that_are_no_themes() {
        let p = Place::new();
        p.write("user/themes/sea.toml", "base = 'nord'");
        p.write("user/themes/s\u{1b}[31mea\u{202e}2.toml", "base = 'nord'");
        p.write("user/themes/\u{1b}.toml", "base = 'nord'");
        p.write("user/themes/large.toml", &"#".repeat(LARGEST as usize + 1));
        crate::testing::pipe(&p.0.0.join("user/themes/pi\u{7}pe.toml"));
        let start = std::time::Instant::now();
        let l = p.read("theme = 'sea'");
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        let own: Vec<_> = l.themes.iter().map(|t| t.name.as_str()).filter(|n| n.contains("ea")).collect();
        assert_eq!((own, l.config.theme.name.as_str()), (vec!["s[31mea2", "sea"], "sea"));
        assert_eq!(l.problems.len(), 2, "{:?}", l.problems);
        assert!(l.problems[0].ends_with("themes/large.toml can't be read: it is larger than 1024 kB"), "{:?}", l.problems);
        assert!(l.problems[1].ends_with("themes/pipe.toml can't be read: it isn't an ordinary file"), "{:?}", l.problems);
    }

    #[test]
    fn a_theme_that_nobody_could_read() {
        let p = Place::new();
        p.write("user/themes/sea.toml", "base = 'nord-light'\nwarn = '#ebcb8b'");
        p.write("user/themes/night.toml", "base = 'gruvbox'\nlight = true\nfg = '#1d2021'");
        p.write("user/themes/swap.toml", "base = 'gruvbox'\nbg = '#ffffff'\nsurface = '#eeeeee'");
        let l = p.read("theme = 'sea'");
        let said = [
            "themes/night.toml: fg can't be read on bg, a lighter one is used",
            "themes/night.toml: “light” says that it is a light theme, but its colours are those of a dark one, so that counts",
            "themes/sea.toml: warn can't be read on bg, a darker one is used",
            "themes/swap.toml: fg, dim, accent, good, warn and info can't be read on bg, darker ones are used",
        ];
        assert_eq!(l.problems, said);
        let nord = Theme::built_in().remove(3);
        assert_eq!(l.config.theme, Theme { name: "sea".into(), warn: l.config.theme.warn, ..nord });
        for (name, light) in [("sea", true), ("night", false), ("swap", true)] {
            let t = l.themes.iter().find(|t| t.name == name).unwrap();
            assert_eq!((t.unreadable(&readable::THEIRS), t.light), (vec![], light), "{name}");
        }
    }

    #[test]
    fn chosen_with_a_command() {
        let p = Place::new();
        let s = p.settings();
        assert_eq!(p.read("theme = 'nord'\naliases.a = 'file'").config.theme.name, "nord");
        let choose = |name: &str, value: Value, instead_of: Option<Value>| {
            s.choose_settings(vec![(name.into(), Some(Choice { value, instead_of }))]).unwrap()
        };
        choose("theme", "rose-pine".into(), Some("nord".into()));
        s.choose_alias("a", Some("own")).unwrap();
        let l = s.read(&Around::default());
        assert_eq!(
            (l.config.theme.name.as_str(), l.in_file["theme"].as_str(), l.config.aliases["a"].as_str()),
            ("rose-pine", Some("nord"), "own")
        );
        // The user writes another theme into the file: that is newer than the choice.
        assert_eq!(p.read("theme = 'gruvbox-light'").config.theme.name, "gruvbox-light");
        // The same when there was none, even if they write the one that is there without any settings.
        choose("theme", "nord".into(), None);
        assert_eq!(p.read("").config.theme.name, "nord");
        assert_eq!(p.read("theme = 'gruvbox'").config.theme.name, "gruvbox");
        // One that follows the desktop is a theme like any other.
        assert_eq!(p.read("theme = 'nord-auto'").config.theme.bg, Theme::built_in()[2].bg);
        let light = s.read(&Around { light: true, known: true, wallpaper: None }).config.theme;
        assert_eq!((light.name.as_str(), light.bg, light.light), ("nord-auto", Theme::built_in()[3].bg, true));
        // Unless the user has written one with that name.
        p.write("user/themes/nord-auto.toml", "base = 'rose-pine'");
        assert_eq!(p.read("theme = 'nord-auto'").config.theme.bg, Theme::built_in()[4].bg);
        s.choose_alias("a", None).unwrap();
        assert_eq!(s.read(&Around::default()).config.aliases.len(), 0);
        // Each setting on its own, and the way back.
        let before = choose("wallpaper.idle", 60.into(), None);
        choose("glass", 0.3.into(), None);
        let l = p.read("theme = 'gruvbox'\nglass = 0.5");
        assert_eq!((l.config.wallpaper.idle, l.config.glass, l.over), (60, 0.5, vec!["glass".to_string(), "theme".into()]));
        // A mistake in the file is no reason to forget anything, and neither is a file that is just being written.
        p.write("system/config.toml", "glass = 0.7");
        for text in ["glass = 0.5\nresults = 'x'", "glass = 0,5", "theme = 'grvbox'\nglass = 0.5", "[wallpaper\nglass = 0.5", ""] {
            assert_eq!(p.read(text).over, Vec::<String>::new(), "{text}");
        }
        fs::remove_file(p.0.0.join("system/config.toml")).unwrap();
        // Only what is over, and not one that was chosen a moment ago.
        let l = p.read("glass = 0.5");
        choose("results", 7.into(), None);
        s.forget(&l);
        assert_eq!((p.read("").config.glass, s.read(&Around::default()).config.results), (0.14, 7));
        let l = p.read("glass = 0.5\nresults = 9");
        choose("results", 8.into(), Some(9.into()));
        s.forget(&l);
        assert_eq!(s.read(&Around::default()).config.results, 8);
        s.choose_settings(vec![("results".into(), None)]).unwrap();
        choose("glass", 0.3.into(), None);
        s.choose_settings(before).unwrap();
        p.read("theme = 'gruvbox'\nglass = 0.5");
        assert_eq!(s.read(&Around::default()).config.wallpaper.idle, 300);
        choose("glass", 0.3.into(), Some(0.5.into()));
        assert_eq!(s.read(&Around::default()).config.glass, 0.3);
        // As drop 7 kept it. And what doesn't fit any more is left out.
        fs::write(p.0.0.join("state/chosen.json"), r#"{"theme":{"name":"nord","instead_of":"gruvbox"},"aliases":{"b":"c"}}"#).unwrap();
        let l = s.read(&Around::default());
        assert_eq!((l.config.theme.name.as_str(), l.config.aliases["b"].as_str()), ("nord", "c"));
        // From drop 7 to this one, back, and here again, with what each of them writes.
        #[derive(Serialize, Deserialize)]
        struct Old {
            theme: Option<ChosenTheme>,
            aliases: BTreeMap<String, String>,
            notice: Option<EntryId>,
        }
        let file = p.0.0.join("state/chosen.json");
        s.choose_alias("d", Some("e")).unwrap();
        let mut old: Old = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert!(
            old.theme.as_ref().is_some_and(|t| t.name == "nord" && t.instead_of.as_deref() == Some("gruvbox")) && old.aliases.len() == 2
        );
        choose("theme", "rose-pine".into(), Some("gruvbox".into()));
        old = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(old.theme.as_ref().unwrap().name, "rose-pine");
        old.theme.as_mut().unwrap().name = "gruvbox-light".into();
        fs::write(&file, serde_json::to_string_pretty(&old).unwrap()).unwrap();
        assert_eq!(s.read(&Around::default()).config.theme.name, "gruvbox-light");
        s.choose_settings(vec![("theme".into(), None)]).unwrap();
        old = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert!(old.theme.is_none() && s.read(&Around::default()).config.theme.name == "gruvbox");
        fs::write(
            &file,
            r#"{"theme":{"name":"nord","instead_of":"gruvbox"},"settings":{"theme":{"value":"rose-pine","instead_of":"gruvbox"}}}"#,
        )
        .unwrap();
        assert_eq!(s.read(&Around::default()).config.theme.name, "rose-pine", "the newer form wins");
        choose("theme", "nord".into(), Some("gruvbox".into()));
        choose("results", 5000.into(), None);
        choose("nonsense", 1.into(), None);
        let l = s.read(&Around::default());
        assert_eq!((l.config.theme.name.as_str(), l.config.results, l.problems.len()), ("nord", 8, 0));
        fs::write(p.0.0.join("state/chosen.json"), "{").unwrap();
        assert_eq!(s.read(&Around::default()).problems.len(), 0);
        // Something that never ends, or never begins.
        for odd in ["/dev/zero", "/dev/tty"] {
            fs::remove_file(&file).unwrap();
            std::os::unix::fs::symlink(odd, &file).unwrap();
            assert_eq!(s.read(&Around::default()).config.theme.name, "gruvbox");
        }
    }

    /// Each of two launchers reads the file, changes something and writes all of it. What the other one has set meanwhile stays.
    #[test]
    fn two_launchers_lose_nothing_of_each_other() {
        let w = Place::new();
        let (one, two) = (w.settings(), w.settings());
        let set = |all: &Settings, who: &str| (0..100).for_each(|n| drop(all.choose_alias(&format!("{who}{n}"), Some("calc 1")).unwrap()));
        std::thread::scope(|s| {
            s.spawn(|| set(&one, "one"));
            s.spawn(|| set(&two, "two"));
        });
        assert_eq!(one.read(&Around::default()).own_aliases.len(), 200);
        // One that doesn't come to an end holds up nobody for long.
        let held = two.alone().unwrap();
        let start = Instant::now();
        assert!(one.choose_alias("later", Some("calc 1")).unwrap_err().contains("another launcher is changing"));
        assert!(start.elapsed() < Duration::from_secs(5));
        drop(held);
        one.choose_alias("later", Some("calc 1")).unwrap();
    }
}
