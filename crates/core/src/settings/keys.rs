//! Every setting in one table: how it is called, what it is for, which values fit, and where it is in `Config`. The file, the command `config` and
//! the page `settings` all read this table, so a new setting is a field in config.rs and a line here.
//!
//! Not in it: `aliases`, which have rules of their own, and the names in `searches`, which the user makes up.
use crate::config::{ALWAYS_ON, Config, RESULTS};
use crate::parse;
use crate::theme::{Theme, names};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Where it stands on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Look,
    Window,
    Search,
    Wallpaper,
    Calendar,
    Plugins,
    Private,
    More,
}

/// What a wrong value could do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Care {
    /// No harm.
    Free,
    /// It says what runs, what is sent where, what is hidden or what it costs. So no backup changes it unasked.
    User,
    /// The same, and it is off until the user switches it on. So a mistake about it in the file means off, whatever was said elsewhere.
    Off,
}

pub struct Key {
    /// As in config.toml: "wallpaper.idle" is `idle` in [wallpaper].
    pub name: &'static str,
    pub group: Group,
    pub label: &'static str,
    pub about: &'static str,
    pub kind: Kind,
    pub care: Care,
    at: fn(&mut Config) -> &mut dyn Held,
}

pub enum Kind {
    Switch,
    /// `slider`: its first, last and step on the page, where the whole range would be too much.
    Number {
        min: f64,
        max: f64,
        whole: bool,
        slider: (f64, f64, f64),
    },
    Choice(&'static [&'static str]),
    Theme,
    /// The name of a font, empty for the launcher's own.
    Font,
    Text(Rule),
    /// A folder of the user's, or empty.
    Folder(Rule),
    /// A command as a list of its words. It can be written as one text.
    Words(Rule),
    List(Rule),
}

/// Which texts fit.
pub struct Rule {
    /// "a list of folders such as [\"~/Documents\"]"
    expected: &'static str,
    fits: fn(&str) -> bool,
    /// Short names for longer values.
    pub names: &'static [(&'static str, &'static str)],
}

/// A value of `Config` as JSON.
trait Held {
    fn get(&self) -> Value;
    fn put(&mut self, value: &Value) -> bool;
}

impl<T: Serialize + DeserializeOwned> Held for T {
    fn get(&self) -> Value {
        serde_json::to_value(self).unwrap_or_default()
    }
    fn put(&mut self, value: &Value) -> bool {
        T::deserialize(value).map(|new| *self = new).is_ok()
    }
}

/// Search engines that have a name in the settings.
const ENGINES: &[(&str, &str)] = &[
    ("duckduckgo", "https://duckduckgo.com/?q=%s"),
    ("google", "https://www.google.com/search?q=%s"),
    ("bing", "https://www.bing.com/search?q=%s"),
    ("brave", "https://search.brave.com/search?q=%s"),
    ("startpage", "https://www.startpage.com/do/search?q=%s"),
    ("kagi", "https://kagi.com/search?q=%s"),
];

const fn whole(min: f64, max: f64) -> Kind {
    Kind::Number { min, max, whole: true, slider: (min, max, 1.) }
}
const fn part(min: f64, max: f64, step: f64) -> Kind {
    Kind::Number { min, max, whole: false, slider: (min, max, step) }
}
const fn rule(expected: &'static str, fits: fn(&str) -> bool) -> Rule {
    Rule { expected, fits, names: &[] }
}

impl Kind {
    const fn slider(self, min: f64, max: f64, step: f64) -> Kind {
        match self {
            Kind::Number { min: least, max: most, whole, .. } => Kind::Number { min: least, max: most, whole, slider: (min, max, step) },
            _ => panic!("only a number has a slider"),
        }
    }
}

type At = fn(&mut Config) -> &mut dyn Held;

const fn key(name: &'static str, group: Group, label: &'static str, about: &'static str, kind: Kind, care: Care, at: At) -> Key {
    Key { name, group, label, about, kind, care, at }
}

use Care::{Free, Off, User};
use Group::{Calendar, Look, More, Plugins, Private, Search, Wallpaper, Window};
use Kind::{Choice, Folder, Font, List, Number, Switch, Text, Words};

/// In the order of the page.
#[rustfmt::skip]
static KEYS: &[Key] = &[
    key("theme", Look, "Theme", "The colours. “theme” shows all of them", Kind::Theme, Free, |c| &mut c.theme.name),
    key("glass", Look, "Glass", "How much of the background shows through the panel", part(0., 1., 0.01), Free, |c| &mut c.glass),
    key("font.mono", Look, "Font for the prompt and the log", "One where all letters are as wide. “font” shows what there is", Font, Free, |c| &mut c.font.mono),
    key("font.sans", Look, "Font for names and texts", "“font” shows what there is", Font, Free, |c| &mut c.font.sans),
    key("font.size", Look, "Size", "1 is the ordinary size", part(0.8, 1.5, 0.05), Free, |c| &mut c.font.size),

    key("window.apps", Window, "Row of apps", "Below the empty prompt. Pinned: those of “pin”. Used: the most used ones too",
        Choice(&["off", "pinned", "used"]), Free, |c| &mut c.window.apps),
    key("window.lines", Window, "Lines of plugins", "Page: only on the page “status”. Bottom: one in the last line. Log: above the log",
        Choice(&["page", "bottom", "log"]), Free, |c| &mut c.window.lines),
    key("window.log", Window, "Log below the empty prompt", "Whole, only the last entry, or off. The down key always brings all of it",
        Choice(&["whole", "last", "off"]), Free, |c| &mut c.window.log),
    key("window.keys", Window, "Last line with the keys", "What the keys do right now", Switch, Free, |c| &mut c.window.keys),
    key("window.hints", Window, "Hints for the start", "A text in the empty prompt, and examples in an empty log", Switch, Free, |c| &mut c.window.hints),
    key("window.width", Window, "Width", "Of the window, at most what fits on the screen", whole(480., 1600.).slider(600., 1200., 20.), Free, |c| &mut c.window.width),
    key("window.place", Window, "Place", "On the screen", Choice(&["middle", "top"]), Free, |c| &mut c.window.place),
    key("window.hide", Window, "Results that never show up", "Of apps, windows, commands, plugins and web. A command that you type in full always does",
        List(rule("a list of these: apps, windows, commands, plugins, web", |t| RESULTS.contains(&t))), Free, |c| &mut c.window.hide),
    key("window.order", Window, "Results that come first", "In this order, of apps, windows, commands and plugins. Empty: what fits best comes first",
        List(rule("a list of these, the first one first: apps, windows, commands, plugins", |t| t != "web" && RESULTS.contains(&t))),
        Free, |c| &mut c.window.order),
    key("window.lines_off", Window, "Plugins without a line", "Their ids, as “plugin” lists them. The line is only on the page “status” then",
        List(rule("a list of ids of plugins such as [\"cricket\"]", |t| plain(t, 100))), Free, |c| &mut c.window.lines_off),

    key("results", Search, "Results", "How many are shown at most", whole(1., 50.).slider(3., 20., 1.), Free, |c| &mut c.results),
    key("web_search", Search, "Search engine", "For “web”: duckduckgo, google, bing, brave, startpage, kagi, or an address with %s for the words. Empty: none",
        Text(Rule { expected: "an address such as \"https://duckduckgo.com/?q=%s\" with one %s for the words, or \"\" for none", fits: web, names: ENGINES }),
        User, |c| &mut c.web_search),
    key("files.folders", Search, "Where “find” looks", "Empty: your own folders, such as Documents and Downloads",
        List(rule("a list of folders such as [\"~/Documents\", \"/data/photos\"]", folder)), Free, |c| &mut c.files.folders),
    key("commands_off", Search, "Commands that are off", "Their names, with a space between them. An app or an alias can have the name then",
        List(rule("a list of commands such as [\"maps\", \"wiki\"], without help, config, settings, plugin, backup and undo", command)), Free, |c| &mut c.commands_off),

    key("wallpaper.max_fps", Wallpaper, "Frames a second", "At most, for every shader", whole(1., 1000.).slider(10., 240., 5.), Free, |c| &mut c.wallpaper.max_fps),
    key("wallpaper.battery", Wallpaper, "On battery", "Still: a picture that doesn't move", Choice(&["still", "slow", "full"]), Free, |c| &mut c.wallpaper.battery),
    key("wallpaper.idle", Wallpaper, "Stop when nobody is there", "After so many seconds without a key or the mouse. 0: never",
        whole(0., 1e6).slider(0., 1800., 30.), Free, |c| &mut c.wallpaper.idle),

    key("calendar.sources", Calendar, "Calendars", "One in each line: .ics files, or folders with them. They are only read. For an address there is “agenda add <address>”",
        List(rule("a list of .ics files, folders and https addresses such as [\"~/Calendars\", \"https://example.org/me.ics\"]", source)),
        Off, |c| &mut c.calendar.sources),
    key("calendar.days", Calendar, "Days", "How many “agenda” shows", whole(1., 90.).slider(1., 31., 1.), Free, |c| &mut c.calendar.days),

    key("plugins", Plugins, "Plugins", "Each one still asks before it may do anything", Switch, Off, |c| &mut c.plugins),
    key("catalogues", Plugins, "More catalogues", "Where “plugin get” looks besides the launcher's own list: https addresses, one in each line",
        List(rule("a list of https addresses such as [\"https://example.org/plugins.json\"]", |a| https(a, 2000))), Off, |c| &mut c.catalogues),

    key("clipboard", Private, "Clipboard history", "Only in memory. Some password managers don't mark their passwords, and then they are in it too",
        Switch, Off, |c| &mut c.clipboard),
    key("notifications.log", Private, "Notifications in the log", "What apps say, only in memory", Switch, Off, |c| &mut c.notifications.log),
    key("notifications.disk", Private, "Keep notifications", "On the disk too, so that they are still there after a restart", Switch, Off, |c| &mut c.notifications.disk),
    key("notifications.mute", Private, "Quiet apps", "Ids of apps whose notifications don't come into the log",
        List(rule("a list of ids of apps such as [\"org.example.Chat\"]", |t| plain(t, 200))), User, |c| &mut c.notifications.mute),
    key("screen_time.on", Private, "Screen time", "How long each app is in front, kept only on this computer", Switch, Off, |c| &mut c.screen_time.on),
    key("screen_time.limit", Private, "Limit for the screen", "Minutes a day, after which it says so. 0: never",
        whole(0., 1440.).slider(0., 720., 15.), Free, |c| &mut c.screen_time.limit),
    key("codes", Private, "2FA codes", "A page with them. Their keys are only in the keyring", Switch, Off, |c| &mut c.codes),

    key("backup.folder", More, "Folder for backups", "Empty: nowhere", Folder(rule("a folder such as \"~/Backups\", or \"\" for none", |t| t.is_empty() || folder(t))),
        Off, |c| &mut c.backup.folder),
    key("backup.every", More, "Make a backup", "By itself, into that folder", Choice(&["off", "daily", "weekly"]), Off, |c| &mut c.backup.every),
    key("backup.keep", More, "Backups to keep", "Older ones are deleted", whole(1., 100.).slider(1., 30., 1.), Free, |c| &mut c.backup.keep),
    key("backup.log", More, "The log in the backup", "With the lines that you typed. Private ones never are", Switch, Free, |c| &mut c.backup.log),
    key("terminal", More, "Terminal", "For programs that need one, such as “foot -e”. Empty: one that is installed",
        Words(rule("a command such as \"foot -e\" or a list of words", |t| t.len() <= 2000 && !t.contains(char::is_control))), User, |c| &mut c.terminal),
];

/// For the backup: what comes back only when the user chooses it there, because it says what runs, or where something is sent or written. The names
/// are those in `Chosen`, with "aliases" for all of them together.
pub(crate) fn careful(name: &str) -> bool {
    ["terminal", "web_search", "aliases", "calendar.sources", "commands_off"].contains(&name)
        || ["searches.", "backup."].iter().any(|start| name.starts_with(start))
}

/// For the backup: what never comes back, because only the user switches it on, or it costs money. The backup says which ones they were.
pub fn never_restored(name: &str) -> bool {
    !careful(name) && find(name).is_none_or(|key| key.care != Care::Free)
}

/// What these are for isn't there yet. Until then nobody knows them, neither the page nor `config` nor the file, or somebody would switch on what
/// does nothing. Whoever adds it takes the name out of here. The tests know them already.
const LATER: &[&str] = if cfg!(test) { &[] } else { &["catalogues", "notifications.", "screen_time.", "codes"] };

/// Tables that a config.toml from before may still have. They do nothing, and nobody has to hear about them.
const GONE: &[&str] = &["assistant", "speech"];

/// Whether this was a table once, or a setting in one.
pub fn gone(name: &str) -> bool {
    GONE.contains(&name.split('.').next().unwrap_or(name))
}

/// All settings that there are.
pub fn all() -> impl Iterator<Item = &'static Key> {
    KEYS.iter().filter(|k| !LATER.iter().any(|later| k.name == *later || later.ends_with('.') && k.name.starts_with(later)))
}

pub fn find(name: &str) -> Option<&'static Key> {
    all().find(|k| k.name == name)
}

/// What can stand at the top of the file.
pub fn top() -> Vec<&'static str> {
    let mut names: Vec<&str> = all().map(|k| k.name.split('.').next().unwrap_or(k.name)).chain(["aliases", "searches"]).collect();
    let mut seen = std::collections::BTreeSet::new();
    names.retain(|name| seen.insert(*name));
    names
}

/// What can stand in one [table].
pub fn within(table: &str) -> Vec<&'static str> {
    all().filter_map(|k| k.name.strip_prefix(table)?.strip_prefix('.')).collect()
}

// ---------- which texts fit ----------

fn plain(text: &str, longest: usize) -> bool {
    !text.trim().is_empty() && text.len() <= longest && !text.contains(char::is_control)
}
fn name(text: &str) -> bool {
    text.is_empty() || plain(text, 100)
}
fn folder(path: &str) -> bool {
    (path.starts_with('/') || path.starts_with("~/") || path == "~") && plain(path, 4000)
}
fn https(address: &str, longest: usize) -> bool {
    address.strip_prefix("https://").is_some_and(|rest| plain(rest, longest) && !rest.contains(char::is_whitespace))
}
fn source(text: &str) -> bool {
    folder(text) || https(text, 4000)
}
fn command(text: &str) -> bool {
    word(text) && plain(text, 100) && !ALWAYS_ON.contains(&text)
}
/// One word that the prompt takes as it is.
pub fn word(text: &str) -> bool {
    !text.is_empty() && !text.starts_with('$') && !text.contains(|c: char| c.is_whitespace() || c.is_control() || "\"'\\|&=".contains(c))
}
/// An address that a browser gets as it is, apart from the words. Or none.
pub fn web(address: &str) -> bool {
    let fits = |c: char| c.is_ascii_alphanumeric() || ":/?=._~%+,@#-&".contains(c);
    address.is_empty() || (https(address, 2000) && address.matches("%s").count() == 1 && address.chars().all(fits))
}

/// The words of a line as entries of a list. The launcher itself shows lists with commas, “apps, windows”, so they can be typed like that too. In a path
/// or an address a comma can be a part of the name, so there it stays.
pub fn list(text: &str) -> Result<Vec<String>, String> {
    let entries = |word: String| match word.contains(',') && !word.contains('/') {
        true => word.split(',').filter(|part| !part.is_empty()).map(String::from).collect(),
        false => vec![word],
    };
    Ok(parse::words(text)?.into_iter().flat_map(entries).collect())
}

// ---------- values ----------

/// Settings written by hand have a few of them.
const LONGEST_LIST: usize = 500;

impl Key {
    pub fn get(&self, config: &mut Config) -> Value {
        (self.at)(config).get()
    }

    /// `value` as it came out of `check`.
    pub fn put(&self, config: &mut Config, themes: &[Theme], value: &Value) -> bool {
        match (&self.kind, themes.iter().find(|t| Some(t.name.as_str()) == value.as_str())) {
            (Kind::Theme, None) => false,
            (Kind::Theme, Some(theme)) => {
                config.theme = theme.clone();
                true
            }
            _ => (self.at)(config).put(value),
        }
    }

    pub fn default(&self) -> Value {
        self.get(&mut Config::default())
    }

    /// The value for a setting about which there is a mistake in the file. None: nothing changes.
    pub fn off(&self) -> Option<Value> {
        match (self.care, &self.kind) {
            (Care::Off, Switch) => Some(false.into()),
            (Care::Off, _) => Some(self.default()),
            _ => None,
        }
    }

    /// The value as it is kept, or what is wrong with it. `called` and `written`: for that sentence.
    pub fn check(&self, value: Value, themes: &[Theme], called: &str, written: &str) -> Result<Value, String> {
        let written = if self.guarded() { String::new() } else { format!(", not {}", short(written)) };
        let must = |expected: &str| Err(format!("“{called}” must be {expected}{written}"));
        match (&self.kind, value) {
            (Switch, v @ Value::Bool(_)) => Ok(v),
            (Switch, _) => must("true or false"),
            (Number { min, max, whole, .. }, v) => {
                let number = v.as_f64().filter(|n| (*min..=*max).contains(n) && (!whole || n.fract() == 0.));
                match number {
                    Some(n) if *whole => Ok((n as i64).into()),
                    Some(n) => Ok(n.into()),
                    None => must(&format!("{} from {min} to {max}", if *whole { "a whole number" } else { "a number" })),
                }
            }
            (Choice(all), Value::String(s)) if all.contains(&s.as_str()) => Ok(s.into()),
            (Choice(all), _) => {
                let (last, first) = all.split_last().expect("a choice");
                must(&format!("{} or \"{last}\"", first.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ")))
            }
            (Kind::Theme, Value::String(s)) if themes.iter().any(|t| t.name == s) => Ok(s.into()),
            (Kind::Theme, Value::String(s)) => Err(format!("there is no theme “{}”. There are: {}", short(&s), names(themes))),
            (Kind::Theme, _) => must("the name of a theme"),
            (Font, Value::String(s)) if name(&s) => Ok(s.into()),
            (Font, _) => must("the name of a font, or \"\" for the one of the launcher"),
            (Text(rule) | Folder(rule), Value::String(s)) => match rule.names.iter().find(|n| n.0.eq_ignore_ascii_case(&s)) {
                Some((_, long)) => Ok((*long).into()),
                None if (rule.fits)(&s) => Ok(s.into()),
                None => must(rule.expected),
            },
            (Words(rule), Value::String(s)) => match parse::words(&s) {
                Ok(words) if (rule.fits)(&s) => Ok(words.into()),
                _ => must(rule.expected),
            },
            (Words(rule) | List(rule), Value::Array(all))
                if all.len() <= LONGEST_LIST && all.iter().all(|v| v.as_str().is_some_and(rule.fits)) =>
            {
                Ok(all.into())
            }
            (Text(rule) | Folder(rule) | Words(rule) | List(rule), _) => must(rule.expected),
        }
    }

    /// What somebody typed after the name, as a value for `check`.
    pub fn typed(&self, text: &str) -> Value {
        let text = text.trim();
        if ["none", "\"\"", "''"].contains(&text) && !matches!(self.kind, Kind::Theme) {
            return self.empty();
        }
        let whole = || match parse::words(text) {
            // "~/My files" in quotes means the same as without.
            Ok(mut words) if words.len() == 1 && text.starts_with(['"', '\'']) => words.remove(0),
            _ => text.to_string(),
        };
        match &self.kind {
            Switch => match text.to_lowercase().as_str() {
                "on" | "true" | "yes" | "1" => true.into(),
                "off" | "false" | "no" | "0" => false.into(),
                _ => text.into(),
            },
            Number { .. } => text.parse::<i64>().map(Value::from).or_else(|_| text.parse::<f64>().map(Value::from)).unwrap_or(text.into()),
            Choice(_) => text.to_lowercase().into(),
            Kind::Theme => text.to_lowercase().split_whitespace().collect::<Vec<_>>().join("-").into(),
            Font | Text(_) | Folder(_) | Words(_) => whole().into(),
            List(_) => list(text).ok().filter(|all| !all.is_empty()).map_or(text.into(), Value::from),
        }
    }

    /// The address of a calendar can have a key in it. So this setting is shown only in part, and never written to the log or a backup.
    pub fn guarded(&self) -> bool {
        self.name == "calendar.sources"
    }

    /// For the user to read.
    pub fn shown(&self, value: &Value) -> String {
        let texts = |all: &[Value]| all.iter().filter_map(Value::as_str).map(|t| self.part(t)).collect::<Vec<_>>();
        match (&self.kind, value) {
            (_, Value::Bool(on)) => if *on { "on" } else { "off" }.into(),
            // As it was written, and not with the digits that come from storing it in less room.
            (Number { whole: false, .. }, v) => (v.as_f64().unwrap_or_default() as f32).to_string(),
            (Font, Value::String(s)) if s.is_empty() => "the launcher's own".into(),
            (_, Value::String(s)) if s.is_empty() => "none".into(),
            (Text(rule), Value::String(s)) => rule.names.iter().find(|n| n.1 == s).map_or(s.as_str(), |n| n.0).into(),
            (_, Value::String(s)) => s.clone(),
            (Words(_), Value::Array(all)) if all.is_empty() => "found by itself".into(),
            (Words(_), Value::Array(all)) => texts(all).join(" "),
            (List(_), Value::Null) => "your own folders".into(),
            (_, Value::Array(all)) if all.is_empty() => "none".into(),
            (_, Value::Array(all)) => texts(all).join(", "),
            (_, v) => v.to_string(),
        }
    }

    /// Which values fit, for the user to read.
    pub fn expected(&self) -> String {
        match &self.kind {
            Switch => "on or off".into(),
            Number { min, max, whole, .. } => format!("{} from {min} to {max}", if *whole { "a whole number" } else { "a number" }),
            Choice(all) => {
                let (last, first) = all.split_last().expect("a choice");
                format!("{} or {last}", first.join(", "))
            }
            Kind::Theme => "the name of a theme. “theme” shows them".into(),
            Font => "the name of a font. “font” shows them".into(),
            Text(rule) | Folder(rule) | Words(rule) | List(rule) => rule.expected.into(),
        }
    }

    /// For the field where one more goes: the first one that `expected` names.
    pub fn example(&self) -> &'static str {
        match &self.kind {
            List(rule) => {
                rule.expected.split('"').nth(1).or(rule.expected.split([':', ',']).nth_back(0).map(str::trim)).unwrap_or_default()
            }
            _ => "",
        }
    }

    /// The value of a field without text.
    pub fn empty(&self) -> Value {
        if matches!(self.kind, Words(_) | List(_)) { Value::Array(vec![]) } else { "".into() }
    }

    /// One entry of a list.
    pub fn part(&self, text: &str) -> String {
        match text.strip_prefix("https://").and_then(|rest| rest.split_once('/')) {
            Some((host, rest)) if self.guarded() && !rest.is_empty() => {
                format!("https://{}/…", host.rsplit('@').next().unwrap_or(host))
            }
            _ => text.into(),
        }
    }
}

/// Of what was written, for a message.
pub fn short(text: &str) -> String {
    let mut out: String = text.chars().take(30).map(|c| if c.is_control() { ' ' } else { c }).collect();
    if out.len() < text.len() {
        out.push('…');
    }
    out
}

/// Numbers that went through JSON or 32 bits still count as the same.
pub fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a.filter(|v| !v.is_null()), b.filter(|v| !v.is_null())) {
        (Some(Value::Number(a)), Some(Value::Number(b))) => a.as_f64().map(|n| n as f32) == b.as_f64().map(|n| n as f32),
        (a, b) => a == b,
    }
}
