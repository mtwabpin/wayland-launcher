//! Reads the settings: `config.toml` and `themes/*.toml`. The launcher never writes there, because on NixOS nobody can. What is chosen with a
//! command is kept in the state folder.
use crate::config::{Config, OnBattery};
use crate::theme::{Around, Theme, following, names};
use crate::{EntryId, parse, paths};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::ops::Range;
use std::path::{Path, PathBuf};
use toml::de::{DeTable, DeValue};

/// All settings at the top of the file. The command “config” shows each of them.
pub const KEYS: [&str; 10] =
    ["theme", "glass", "results", "terminal", "web_search", "clipboard", "plugins", "aliases", "wallpaper", "files"];
pub const FILE: &str = "config.toml";
const THEMES: &str = "themes";
const CHOSEN: &str = "chosen.json";

/// Where settings come from: folders with a `config.toml`, the later ones win.
pub struct Settings {
    folders: Vec<PathBuf>,
    state: PathBuf,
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
    /// The theme that the files name, if they name one.
    pub theme: Option<String>,
}

/// What was chosen with a command.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Chosen {
    theme: Option<ChosenTheme>,
    aliases: BTreeMap<String, String>,
    /// The entry in the log that says what is wrong with the settings.
    notice: Option<EntryId>,
}

/// It counts until the files name another theme than they did when it was chosen, or name one for the first time.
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
        Settings { folders, state: paths::state() }
    }
}

impl Settings {
    pub fn new(folders: Vec<PathBuf>, state: PathBuf) -> Settings {
        Settings { folders, state }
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
        for folder in &self.folders {
            let path = folder.join(FILE);
            let before = out.problems.len();
            let text = read(&path, &mut out.problems);
            if text.is_none() && out.problems.len() > before {
                out.config.plugins = false; // Perhaps it says so.
            }
            if let Some(text) = text {
                let name = if folder == self.folder() { FILE.into() } else { paths::short(&path) };
                read_config(name, &text, &mut out);
            }
        }
        let chosen = self.chosen();
        if let Some(t) = chosen.theme.filter(|t| t.instead_of == out.theme)
            && let Some(t) = out.themes.iter().find(|o| o.name == t.name)
        {
            out.config.theme = t.clone();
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
        fs::read(self.state.join(CHOSEN)).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default()
    }

    fn choose(&self, change: impl FnOnce(&mut Chosen)) -> Result<(), String> {
        let mut chosen = self.chosen();
        change(&mut chosen);
        let (file, new) = (self.state.join(CHOSEN), self.state.join(format!("{CHOSEN}.new")));
        let text = serde_json::to_string_pretty(&chosen).expect("plain data");
        let save = || {
            paths::private(&self.state)?;
            fs::write(&new, text)?;
            fs::rename(&new, &file)
        };
        save().map_err(|e| format!("can't save this in {}: {e}", paths::short(&file)))
    }

    /// None: the one in the files.
    pub fn choose_theme(&self, name: Option<&str>, instead_of: Option<&str>) -> Result<(), String> {
        self.choose(|c| c.theme = name.map(|n| ChosenTheme { name: n.into(), instead_of: instead_of.map(String::from) }))
    }

    /// None: remove it.
    pub fn choose_alias(&self, name: &str, line: Option<&str>) -> Result<(), String> {
        self.choose(|c| match line {
            Some(line) => drop(c.aliases.insert(name.into(), line.into())),
            None => drop(c.aliases.remove(name)),
        })
    }

    /// Kept, so that after a restart the same mistake replaces what the log says about it.
    pub fn notice(&self) -> Option<EntryId> {
        self.chosen().notice
    }
    pub fn set_notice(&self, id: Option<EntryId>) -> Result<(), String> {
        self.choose(|c| c.notice = id)
    }
}

fn read(path: &Path, problems: &mut Vec<String>) -> Option<String> {
    let problem = match fs::read_to_string(path) {
        Ok(text) => return Some(text),
        // No settings are fine, but a link that leads nowhere isn't.
        Err(e) if e.kind() == ErrorKind::NotFound && fs::symlink_metadata(path).is_err() => return None,
        Err(e) if e.kind() == ErrorKind::NotFound => "is a link to a file that doesn't exist".into(),
        Err(e) if e.kind() == ErrorKind::InvalidData => "isn't UTF-8 text".into(),
        Err(e) => format!("can't be read: {e}"),
    };
    problems.push(format!("{} {problem}", paths::short(path)));
    None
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

    fn wrong(&mut self, key: &str, value: &Spanned<DeValue>, expected: &str) {
        let written = short(self.text.get(value.span()).unwrap_or_default());
        self.problem(value.span(), format!("“{key}” must be {expected}, not {written}"));
    }

    fn table<'v, 't>(&mut self, key: &str, value: &'v Spanned<DeValue<'t>>) -> Option<&'v DeTable<'t>> {
        if let DeValue::Table(t) = value.get_ref() {
            return Some(t);
        }
        self.wrong(key, value, &format!("a table: [{key}]"));
        None
    }

    fn number(&mut self, key: &str, value: &Spanned<DeValue>, range: std::ops::RangeInclusive<f64>, whole: bool) -> Option<f64> {
        let number: Option<f64> = match value.get_ref() {
            DeValue::Integer(i) => i64::from_str_radix(i.as_str(), i.radix()).ok().map(|i| i as f64),
            DeValue::Float(f) if !whole => f.as_str().parse().ok(),
            _ => None,
        };
        let number = number.filter(|n| range.contains(n));
        if number.is_none() {
            let kind = if whole { "a whole number" } else { "a number" };
            self.wrong(key, value, &format!("{kind} from {} to {}", range.start(), range.end()));
        }
        number
    }

    fn text(&mut self, key: &str, value: &Spanned<DeValue>, expected: &str) -> Option<String> {
        if let DeValue::String(s) = value.get_ref() {
            return Some(s.to_string());
        }
        self.wrong(key, value, expected);
        None
    }
}

fn short(text: &str) -> String {
    let mut out: String = text.chars().take(30).map(|c| if c.is_control() { ' ' } else { c }).collect();
    if out.len() < text.len() {
        out.push('…');
    }
    out
}

/// In the order of the file, so that mistakes are too.
fn entries<'v, 't>(table: &'v DeTable<'t>) -> Vec<(&'v Spanned<std::borrow::Cow<'t, str>>, &'v Spanned<DeValue<'t>>)> {
    let mut all: Vec<_> = table.iter().collect();
    all.sort_by_key(|(k, _)| k.span().start);
    all
}

fn read_config(name: String, text: &str, out: &mut Loaded) {
    let Loaded { config, themes, problems, theme: named, .. } = out;
    let before = problems.len();
    let (mut file, table) = File::parse(name, text, problems);
    // Parts of a broken file are lost. If one of them may have been about plugins, they are off.
    let doubtful = file.problems.len() > before && text.contains("plugins");
    for (key, value) in entries(&table) {
        let name: &str = key.get_ref();
        match name {
            "theme" => {
                if let Some(t) = file.text(name, value, "the name of a theme") {
                    match themes.iter().find(|o| o.name == t) {
                        Some(theme) => {
                            config.theme = theme.clone();
                            *named = Some(t);
                        }
                        None => {
                            let text = format!("there is no theme “{}”. There are: {}", short(&t), names(themes));
                            file.problem(value.span(), text);
                        }
                    }
                }
            }
            "glass" => config.glass = file.number(name, value, 0.0..=1.0, false).map_or(config.glass, |n| n as f32),
            "results" => config.results = file.number(name, value, 1.0..=50.0, true).map_or(config.results, |n| n as usize),
            "terminal" => {
                let words = match value.get_ref() {
                    DeValue::String(s) => parse::words(s).ok(),
                    DeValue::Array(a) => {
                        let text = |v: &Spanned<DeValue>| if let DeValue::String(s) = v.get_ref() { Some(s.to_string()) } else { None };
                        a.iter().map(text).collect()
                    }
                    _ => None,
                };
                match words {
                    Some(w) => config.terminal = w,
                    None => file.wrong(name, value, "a command such as \"foot -e\" or a list of words"),
                }
            }
            "web_search" => {
                let expected = "an address such as \"https://duckduckgo.com/?q=%s\" with one %s for the words, or \"\" for none";
                match file.text(name, value, expected) {
                    Some(t) if t.is_empty() || searches(&t) => config.web_search = t,
                    Some(_) => file.wrong(name, value, expected),
                    None => {}
                }
            }
            "clipboard" => match value.get_ref() {
                DeValue::Boolean(b) => config.clipboard = *b,
                _ => file.wrong(name, value, "true or false"),
            },
            "plugins" => match value.get_ref() {
                DeValue::Boolean(b) => config.plugins = *b,
                _ => {
                    config.plugins = false; // Whoever writes "no" or 0 wants them off.
                    file.wrong(name, value, "true or false");
                }
            },
            "aliases" => {
                let Some(table) = file.table(name, value) else { continue };
                for (key, value) in entries(table) {
                    let Some(line) = file.text(key.get_ref(), value, "a line in quotes") else { continue };
                    match parse::alias(key.get_ref(), &line) {
                        Ok(()) => drop(config.aliases.insert(key.get_ref().to_string(), line)),
                        Err(e) => file.problem(key.span(), e),
                    }
                }
            }
            "wallpaper" => {
                let Some(table) = file.table(name, value) else { continue };
                let w = &mut config.wallpaper;
                for (key, value) in entries(table) {
                    let name: &str = key.get_ref();
                    match name {
                        "max_fps" => w.max_fps = file.number(name, value, 1.0..=1000.0, true).map_or(w.max_fps, |n| n as u32),
                        "idle" => w.idle = file.number(name, value, 0.0..=1e6, true).map_or(w.idle, |n| n as u32),
                        "battery" => match value.get_ref() {
                            DeValue::String(s) if s == "still" => w.battery = OnBattery::Still,
                            DeValue::String(s) if s == "slow" => w.battery = OnBattery::Slow,
                            DeValue::String(s) if s == "full" => w.battery = OnBattery::Full,
                            _ => file.wrong(name, value, "\"still\", \"slow\" or \"full\""),
                        },
                        _ => file.unknown(key, " of [wallpaper]", &["max_fps", "battery", "idle"]),
                    }
                }
            }
            "files" => {
                let Some(table) = file.table(name, value) else { continue };
                for (key, value) in entries(table) {
                    if key.get_ref() != "folders" {
                        file.unknown(key, " of [files]", &["folders"]);
                        continue;
                    }
                    let folder = |v: &Spanned<DeValue>| match v.get_ref() {
                        DeValue::String(s) if s.starts_with('/') || s.starts_with("~/") || s == "~" => Some(s.to_string()),
                        _ => None,
                    };
                    match value.get_ref() {
                        DeValue::Array(all) if all.iter().all(|v| folder(v).is_some()) => {
                            config.files.folders = Some(all.iter().filter_map(folder).collect())
                        }
                        _ => file.wrong("folders", value, "a list of folders such as [\"~/Documents\", \"/data/photos\"]"),
                    }
                }
            }
            _ => file.unknown(key, "", &KEYS),
        }
    }
    if doubtful {
        config.plugins = false;
    }
}

/// An address that a browser gets as it is, apart from the words.
fn searches(address: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || ":/?=._~%+,@#-&".contains(c);
    address.starts_with("https://") && address.matches("%s").count() == 1 && address.chars().all(plain)
}

fn read_themes(folder: &Path, out: &mut Loaded) {
    let mut files: Vec<PathBuf> = fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path()).collect();
    files.retain(|f| f.extension().is_some_and(|e| e == "toml") && !f.file_name().is_some_and(|n| n.as_encoded_bytes().starts_with(b".")));
    files.sort();
    for path in files {
        let Some(text) = read(&path, &mut out.problems) else { continue };
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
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
    fn chosen_with_a_command() {
        let p = Place::new();
        let s = p.settings();
        assert_eq!(p.read("theme = 'nord'\naliases.a = 'file'").config.theme.name, "nord");
        s.choose_theme(Some("rose-pine"), Some("nord")).unwrap();
        s.choose_alias("a", Some("own")).unwrap();
        let l = s.read(&Around::default());
        assert_eq!((l.config.theme.name.as_str(), l.theme.as_deref(), l.config.aliases["a"].as_str()), ("rose-pine", Some("nord"), "own"));
        // The user writes another theme into the file: that is newer than the choice.
        assert_eq!(p.read("theme = 'gruvbox-light'").config.theme.name, "gruvbox-light");
        // The same when there was none, even if they write the one that is there without any settings.
        s.choose_theme(Some("nord"), None).unwrap();
        assert_eq!(p.read("").config.theme.name, "nord");
        assert_eq!(p.read("theme = 'gruvbox'").config.theme.name, "gruvbox");
        // One that follows the desktop is a theme like any other.
        assert_eq!(p.read("theme = 'nord-auto'").config.theme.bg, Theme::built_in()[2].bg);
        let light = s.read(&Around { light: true, wallpaper: None }).config.theme;
        assert_eq!((light.name.as_str(), light.bg, light.light), ("nord-auto", Theme::built_in()[3].bg, true));
        // Unless the user has written one with that name.
        p.write("user/themes/nord-auto.toml", "base = 'rose-pine'");
        assert_eq!(p.read("theme = 'nord-auto'").config.theme.bg, Theme::built_in()[4].bg);
        s.choose_alias("a", None).unwrap();
        assert_eq!(s.read(&Around::default()).config.aliases.len(), 0);
        fs::write(p.0.0.join("state/chosen.json"), "{").unwrap();
        assert_eq!(s.read(&Around::default()).problems.len(), 0);
    }
}
