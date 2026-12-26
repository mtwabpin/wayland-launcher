//! Shared plugins of Kolahal, an Android launcher (https://github.com/mtwabpin/kolahal). They have no plugin.toml: a header of comments
//! says what they are and what they want, `-- @uses internet` in Lua or `// @uses internet` in JavaScript. Here it becomes a normal
//! manifest, so the user reads it and agrees to it like to any other, and the same checks refuse what it doesn't say. The plugin's file
//! stays as it is. How such a plugin runs is in `worker/kolahal.rs`.
use crate::files::Held;
use crate::manifest::{Command, Files, Internet, Key, Manifest, Permissions, Plain, Setting, Timer, When};
use crate::manifest::{covers, duration, is_host_rule, is_word, time_of_day};
use launcher_core::CommandInfo;
use launcher_core::entry::clean;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// A header can't be without end. Kolahal's own plugins have up to 25 lines with an @.
const LINES: usize = 200;
const OPTIONS: usize = 40;
const TIMES: usize = 12;
const MODULES: usize = 20;
const SECRETS: usize = 10;
const HOSTS: usize = 50;
const CHOICES: usize = 30;
/// The longest file with code, as `Held::code` reads it.
const CODE: usize = 1 << 20;
/// What it can't use. A longer list would hide what the user has to read.
const MISSING: usize = 12;
/// As in Kolahal: no more often.
const OFTEN: u64 = 15 * 60;

/// What `@uses` can name, and what of it isn't here. The words follow “It can't use”.
const USES: &[(&str, &str)] = &[
    ("internet", ""),
    ("clipboard", ""),
    ("files", ""),
    ("schedule", ""),
    ("tty", ""),
    ("commands", ""),
    ("todos", ""),
    ("notes", ""),
    ("reminders", ""),
    ("calendar", ""),
    ("feeds", ""),
    ("add", ""),
    ("notifications", "the notifications of other apps"),
    ("apps", "the list of your apps"),
    ("usage", "how long you use your apps"),
    ("dnd", "Do Not Disturb"),
    ("work", "the work profile of a phone"),
    ("effects", "effects over the window"),
    ("termux", "Termux, a terminal for phones"),
    ("backup", "the backup"),
    ("wallpaper", "the wallpaper"),
];

/// What the layer in the worker needs to know of the header.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Header {
    pub title: String,
    /// The names of `@uses` that Kolahal knows, also those that aren't here.
    pub uses: Vec<String>,
    pub hosts: Vec<String>,
    /// The names of its keys.
    pub secrets: Vec<String>,
    /// `@notify`: it wants to show notifications.
    pub notify: bool,
    /// The kind of card of its widget, which is a page here.
    pub widget: Option<String>,
    /// `@page month`: the words that its page runs with.
    pub page: Option<String>,
    pub modules: Vec<String>,
    pub options: Vec<Choice>,
    /// `@at`, as "HH:MM".
    pub times: Vec<String>,
    /// The names of `@on` that happen here too.
    pub events: Vec<String>,
    /// For the user: what will not work.
    #[serde(skip)]
    pub missing: Vec<String>,
}

/// An `@option`. The manifest has it as a setting; this is how the plugin wants to read it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Choice {
    pub name: String,
    pub default: String,
    pub choices: Vec<String>,
    /// "number", "date", "time", "app", or nothing for text.
    pub kind: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub decimals: usize,
}

/// Opens the page of such a plugin. Its own command writes to the log, so both need a name.
pub const GUI: &str = "gui";
pub fn gui() -> CommandInfo {
    CommandInfo { name: GUI.into(), usage: "<plugin> [<words>]".into(), about: "Open the page of a plugin made for Kolahal".into() }
}

impl Header {
    /// Where it comes from, and what won't work, for the user who decides about it.
    pub fn origin(&self) -> String {
        let start = "Made for Kolahal, an Android launcher";
        if self.missing.is_empty() { format!("{start}.") } else { format!("{start}. It can't use: {}.", self.missing.join(", ")) }
    }
    /// The settings as the layer gets them, with what the user agreed to: `allowed("clipboard")` asks for it.
    /// `name`: its title, unless that belongs to another plugin.
    pub fn start(&self, id: &str, name: &str, may: impl Fn(&'static str) -> bool) -> Value {
        let here = |u: &&String| USES.iter().any(|(name, missing)| name == u && missing.is_empty());
        let allowed: Vec<&String> = self.uses.iter().filter(here).filter(|u| permission(u).is_none_or(&may)).collect();
        let mut v = serde_json::to_value(self).unwrap_or_default();
        (v["id"], v["title"]) = (id.into(), name.into());
        v["allowed"] = json!(allowed);
        v["notify"] = (self.notify && may("notify")).into();
        v
    }
    /// The file of a module: only those that the header names.
    pub fn module(&self, name: &str, main: &str) -> Option<String> {
        let ending = main.rsplit_once('.')?.1;
        self.modules.iter().any(|m| m == name).then(|| format!("modules/{name}.{ending}"))
    }
}

/// The permission behind a name of `@uses`.
fn permission(uses: &str) -> Option<&'static str> {
    Some(match uses {
        "internet" => "internet",
        "clipboard" => "copy",
        "files" => "files",
        "commands" => "commands",
        _ => return list(uses).map(|_| "lists"),
    })
}
/// What a plugin does with the user's lists when it names this.
fn list(uses: &str) -> Option<&'static str> {
    Some(match uses {
        "todos" => "todos",
        "notes" => "notes",
        "reminders" => "reminders",
        "calendar" => "calendars",
        "feeds" => "articles",
        "add" => "adding to them",
        _ => return None,
    })
}

/// The id of a plugin whose name in Kolahal is `name`: the same, unless it can't be a word in the prompt. “2048” would take a calculation
/// from the calculator, so it is `k-2048`, and “weather” and “focus” are words of the launcher, so they are `k-weather` and `k-focus`. This is
/// the only place that decides it.
pub fn id(name: &str) -> Option<String> {
    [name.to_string(), format!("{EXTRA}{name}")].into_iter().find(|n| is_word(n) && !TAKEN.contains(&n.as_str()))
}
/// Back again: the name in Kolahal of the plugin that has this id here.
pub fn name_there(id: &str) -> &str {
    id.strip_prefix(EXTRA).filter(|name| self::id(name).as_deref() == Some(id)).unwrap_or(id)
}
const EXTRA: &str = "k-";
/// The plugins that come with the launcher and their commands, `gui`, and what Kolahal's collection calls like a command of the launcher: see
/// `assembly/tests/names.rs`.
const TAKEN: [&str; 8] = ["currency", "feeds", "focus", "gui", "note", "notes", "todo", "weather"];

/// plugin.toml, or without one the header of the file with the name of the folder. With plugin.toml, that alone counts.
pub fn manifest(held: &Held, folder: &str) -> Result<Manifest, String> {
    match held.manifest() {
        Ok(text) => crate::manifest::parse(&text),
        Err(error) if held.has_manifest() => Err(format!("plugin.toml: {}", error.trim_start_matches("plugin.toml: "))),
        Err(error) => headed(folder, |file| held.code(file).ok()).unwrap_or(Err(error)),
    }
}

/// The same for files that aren't on the disk yet: below `scripts/<name>/` in the collection, by path. Its folder gets the name
/// `Manifest::id`.
pub fn prepare(name: &str, files: &mut BTreeMap<String, String>) -> Result<Manifest, String> {
    if let Some(text) = files.get("plugin.toml") {
        return crate::manifest::parse(text);
    }
    // Looked for as in its folder later, or the user would read about another file than the one that runs.
    let folder = id(name).unwrap_or_default();
    headed(&folder, |file| files.get(file).filter(|text| text.len() <= CODE).cloned())
        .unwrap_or_else(|| Err(format!("“{}” has no {0}.lua or {0}.js that begins with lines such as “-- @title”", clean(name))))
}

/// None: there is no such file with a header.
fn headed(folder: &str, read: impl Fn(&str) -> Option<String>) -> Option<Result<Manifest, String>> {
    let id = id(folder)?;
    for name in [Some(folder), folder.strip_prefix(EXTRA)].into_iter().flatten().filter(|n| is_file(n)) {
        for file in [format!("{name}.lua"), format!("{name}.js")] {
            if let Some(source) = read(&file).filter(|s| lines(s).next().is_some()) {
                return Some(parse(&id, &file, &source));
            }
        }
    }
    None
}

/// The lines of the header, as ("uses", "internet"): all comments before the first line of code.
fn lines(source: &str) -> impl Iterator<Item = (&str, &str)> {
    let all = source
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .take_while(|l| l.is_empty() || l.starts_with("--") || l.starts_with("//"));
    let named = all.filter_map(|l| {
        let l = l[2.min(l.len())..].trim_start().strip_prefix('@')?;
        let end = l.find(|c: char| !c.is_ascii_lowercase()).unwrap_or(l.len());
        let (name, rest) = l.split_at(end);
        (end > 0 && rest.chars().next().is_none_or(char::is_whitespace)).then(|| (name, rest.trim()))
    });
    named.take(LINES)
}

/// Words with commas or spaces between them.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split([',', ' ', '\t']).filter(|w| !w.is_empty())
}

/// Text for the user, of one line.
fn short(text: &str, most: usize) -> String {
    let text = clean(text);
    let text = text.trim();
    if text.chars().count() <= most { text.into() } else { text.chars().take(most - 1).collect::<String>().trim_end().to_string() + "…" }
}

/// A word of the author in a sentence of the launcher: only what names are made of. So it can't end the quotation marks and go on in the
/// words of the launcher.
fn named(word: &str) -> String {
    let fine = |c: &char| c.is_ascii_alphanumeric() || "-_.:/*".contains(*c);
    let name = short(&word.chars().filter(fine).collect::<String>(), 30);
    if name.is_empty() { "?".into() } else { name }
}

fn push(list: &mut Vec<String>, word: &str) {
    if !list.iter().any(|w| w == word) {
        list.push(word.into());
    }
}

/// Never more than the user reads. Looking for each word of a long line in a list that grows with it would hold up the start of the launcher.
fn miss(list: &mut Vec<String>, what: &str) {
    if list.len() < MISSING - 1 {
        push(list, what);
    } else if list.len() < MISSING && !list.iter().any(|w| w == what) {
        list.push("and more".into());
    }
}

pub fn parse(id: &str, file: &str, source: &str) -> Result<Manifest, String> {
    let first = |name: &str| lines(source).find(|l| l.0 == name).map(|l| l.1);
    let all = |name: &'static str| lines(source).filter(move |l| l.0 == name).map(|l| l.1);
    let mut h = Header { title: first("title").map(|t| short(t, 60)).filter(|t| !t.is_empty()).unwrap_or(id.into()), ..Header::default() };

    let known = |w: &str| USES.iter().find(|u| u.0 == w);
    for word in all("uses").flat_map(words).map(str::to_ascii_lowercase) {
        let Some((name, missing)) = known(&word) else {
            miss(&mut h.missing, &format!("“{}”, which this launcher doesn't know", named(&word)));
            continue;
        };
        push(&mut h.uses, name);
        if !missing.is_empty() {
            miss(&mut h.missing, missing);
        }
    }
    let screen = h.uses.iter().any(|u| u == "tty");
    h.notify = first("notify").is_some();
    h.widget = first("widget").filter(|_| !screen).and_then(|w| w.split_whitespace().next()).map(|w| short(w, 20));
    h.page = first("page").map(|p| short(p, 200));
    h.modules = all("modules").flat_map(words).filter(|m| is_file(m)).take(MODULES).map(String::from).collect();
    if first("web").is_some() {
        miss(&mut h.missing, "cards that are a web page");
    }
    if first("share").is_some() {
        miss(&mut h.missing, "what other apps share with a phone");
    }
    if first("shaders").is_some() {
        miss(&mut h.missing, "shaders of its own");
    }

    // Its hosts. Without `@connects` it may reach every website, as in Kolahal, and the user reads that.
    let internet = h.uses.iter().any(|u| u == "internet");
    for host in all("connects").flat_map(words).map(|w| w.to_ascii_lowercase()).filter(|_| internet) {
        let host = host.trim_end_matches('.');
        if h.hosts.len() < HOSTS && is_host_rule(host) {
            push(&mut h.hosts, host);
        } else {
            miss(&mut h.missing, &format!("the website “{}”", named(host)));
        }
    }
    if internet && first("connects").is_none() {
        h.hosts.push("*".into());
    }

    let mut timers = vec![];
    if !screen {
        if let Some(every) = first("every").and_then(duration).filter(|s| *s > 0) {
            timers.push(Timer { name: "every".into(), when: When::Every(every.max(OFTEN) / 60 * 60) });
        }
        for time in first("at").into_iter().flat_map(words).filter_map(minutes).take(TIMES) {
            let (text, name) = (format!("{:02}:{:02}", time / 60, time % 60), format!("at-{:02}-{:02}", time / 60, time % 60));
            if !h.times.contains(&text) {
                h.times.push(text);
                timers.push(Timer { name, when: When::At(time) });
            }
        }
        h.times.sort();
    }

    // Only the start of the launcher has an event of its own so far.
    let mut events = vec![];
    for word in all("on").flat_map(words).map(str::to_ascii_lowercase).filter(|w| !screen && !w.contains('.')) {
        if word == "boot" {
            push(&mut events, "start");
            push(&mut h.events, "boot");
        } else {
            miss(&mut h.missing, &format!("the event “{}”", named(&word)));
        }
    }

    let mut settings: Vec<Setting> = vec![];
    for line in all("option") {
        let Some((option, about)) = option(line) else { continue };
        if settings.len() == OPTIONS || settings.iter().any(|s| s.name == option.name) {
            continue;
        }
        settings.push(Setting {
            name: option.name.clone(),
            label: option.name.clone(),
            about,
            choices: option.choices.clone(),
            default: option.default.as_str().into(),
        });
        h.options.push(option);
    }

    let mut secrets: Vec<Key> = vec![];
    for line in all("secret").filter(|l| !l.is_empty()) {
        match secret(line, &h.hosts) {
            Some(key) if secrets.len() < SECRETS && !secrets.iter().any(|s| s.name == key.name) => {
                h.secrets.push(key.name.clone());
                secrets.push(key);
            }
            _ => miss(&mut h.missing, &format!("the key “{}”", named(line.split_whitespace().next().unwrap_or_default()))),
        }
    }

    // The header has no reasons, and the launcher doesn't invent one: the page says that there is none, see `Want::text`.
    let why = String::new;
    let service = first("service").map(|s| short(s, 100)).filter(|s| !s.is_empty());
    let uses = |name: &str| h.uses.iter().any(|u| u == name);
    let lists: Vec<&'static str> = h.uses.iter().filter_map(|u| list(u)).collect();
    let plain = || Plain { why: why(), ..Plain::default() };
    let permissions = Permissions {
        internet: (!h.hosts.is_empty())
            .then(|| Internet { hosts: h.hosts.clone(), why: service.as_ref().map_or_else(why, |s| format!("It gets its data from {s}")) }),
        open: internet.then(plain),
        notify: h.notify.then(plain),
        copy: uses("clipboard").then(plain),
        commands: uses("commands").then(plain),
        lists: (!lists.is_empty()).then(|| Plain { names: lists, ..plain() }),
        secrets,
        files: uses("files").then(|| Files { write: true, why: why() }),
        ..Permissions::default()
    };

    // “days-since [list|add]”: without the name.
    let usage = first("usage").unwrap_or_default();
    let stem = file.rsplit_once('.').map_or(id, |f| f.0);
    let usage = usage.strip_prefix(stem).filter(|r| r.is_empty() || r.starts_with(' ')).unwrap_or(usage);
    let about = short(first("desc").unwrap_or_default(), 300);
    Ok(Manifest {
        id: id.into(),
        name: h.title.clone(),
        version: first("version").map(crate::manifest::version).filter(|v| !v.is_empty()).unwrap_or("1".into()),
        about: about.clone(),
        main: file.into(),
        commands: vec![Command { name: id.into(), usage: short(usage, 200), about }],
        search: None,
        timers,
        events,
        settings,
        permissions,
        kolahal: Some(Arc::new(h)),
    })
}

/// No dot and no slash, so it can't lead anywhere else.
fn is_file(name: &str) -> bool {
    !name.is_empty() && name.len() <= 40 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// "7:30" is 07:30 here.
fn minutes(text: &str) -> Option<u32> {
    let text = text.trim();
    time_of_day(text).or_else(|| time_of_day(&format!("0{text}")))
}

/// `API_KEY api.example.org Where you get it`. Only one website gets a key here, and only one that the plugin may ask.
fn secret(line: &str, hosts: &[String]) -> Option<Key> {
    let (name, rest) = line.split_once(char::is_whitespace)?;
    let (host, about) = rest.trim_start().split_once(char::is_whitespace).unwrap_or((rest.trim_start(), ""));
    let host = host.to_ascii_lowercase();
    let fine = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let one = !host.starts_with('*') && is_host_rule(&host) && covers(hosts, &host);
    let known = one || host == "*" && hosts.contains(&host);
    let about = short(about, 200);
    let about = if about.is_empty() { "The author doesn't say where you get it".into() } else { about };
    (known && name.len() <= 40 && name.chars().all(fine)).then(|| Key { name: name.into(), about, host })
}

/// `goal 8 [number 0..20 glasses] What you aim for`: the option, and what the user reads about it.
fn option(line: &str) -> Option<(Choice, String)> {
    let (name, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let fine = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if name.is_empty() || name.len() > 32 || !name.starts_with(|c: char| c.is_ascii_alphabetic()) || !name.chars().all(fine) {
        return None;
    }
    let rest = rest.trim_start();
    let (raw, rest) = match rest.strip_prefix('"').and_then(|r| r.split_once('"')) {
        Some((text, after)) => (text, after),
        None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
    };
    let quoted = line[name.len()..].trim_start().starts_with('"');
    let choices: Vec<String> = if quoted || !raw.contains('|') {
        vec![]
    } else {
        raw.split('|').map(|c| short(c, 60)).filter(|c| !c.is_empty()).take(CHOICES).collect()
    };
    let mut option = Choice {
        name: name.into(),
        default: choices.first().cloned().unwrap_or_else(|| clean(raw).chars().take(500).collect()),
        choices,
        ..Choice::default()
    };
    let rest = rest.trim();
    // `[number 0..20 glasses]`
    let field = rest.strip_prefix('[').and_then(|r| r.split_once(']')).filter(|_| option.choices.is_empty());
    let Some((inside, about)) = field else { return Some((option, short(rest, 300))) };
    let mut words = inside.split_whitespace();
    let kind = words.next().unwrap_or_default();
    if !["number", "date", "time", "app"].contains(&kind) {
        return Some((option, short(rest, 300)));
    }
    let limits = words.next().unwrap_or_default();
    if kind == "number" {
        let (min, max) = limits.split_once("..").unwrap_or_default();
        (option.min, option.max) = (number(min), number(max));
        let digits = |t: &str| number(t).map_or(0, |_| t.split_once('.').map_or(0, |d| d.1.len()));
        option.decimals = digits(min).max(digits(max)).max(digits(&option.default)).min(6);
    }
    option.kind = kind.into();
    let about = about.trim();
    let what = if inside == kind { format!("a {kind}").replace("a app", "the name of an app") } else { inside.replace("..", " to ") };
    Some((option, short(&format!("{about}{}{what}", if about.is_empty() { "" } else { ": " }), 300)))
}

fn number(text: &str) -> Option<f64> {
    text.parse().ok().filter(|n: &f64| n.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// It is read at each start, before anybody has agreed to anything.
    #[test]
    fn a_header_as_long_as_a_file_can_be() {
        let long = |line: &str, word: &dyn Fn(usize) -> String| {
            let mut text = format!("-- @uses internet\n{line}");
            (0..)
                .map(|n| word(n) + " ")
                .take_while(|w| {
                    text.push_str(w);
                    text.len() < 1_000_000
                })
                .for_each(drop);
            text
        };
        let start = std::time::Instant::now();
        for name in ["on", "uses", "connects", "at", "modules", "option", "secret", "desc", "every", "no-such"] {
            for word in [&(|n| format!("w{n:x}")) as &dyn Fn(usize) -> String, &|n| format!("h{n:x}.example.org"), &|n| format!("{n}|")] {
                let m = parse("x", "x.lua", &long(&format!("-- @{name} "), word)).unwrap();
                assert!(m.kolahal.unwrap().missing.len() <= MISSING, "{name}");
            }
            // The same in many lines.
            parse("x", "x.lua", &long("", &|n| format!("\n-- @{name} w{n:x}"))).unwrap();
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(5), "{:?}", start.elapsed());
    }

    const HEADER: &str = r#"-- tides.lua — high and low water.
-- @title Tides
-- @desc High and low water of today
-- @command
-- @usage tides [<place>]
-- @version 1.4
-- @widget stat 2x1
-- @page day today
-- @every 5m
-- @at 7:00, 18:30 07:00
-- @on boot, unlock
-- @notify
-- @uses internet, clipboard
-- @uses usage
-- @connects api.tides.example, *.water.example localhost
-- @service The Water Board
-- @option place "Den Helder" Where you are
-- @option unit m|ft Metres or feet
-- @option goal 8 [number 0..20.5 hours] How long
-- @modules parse, ../../secret
local text = "-- @uses files"
-- @uses files
"#;

    #[test]
    fn a_header_becomes_a_manifest() {
        let m = parse("tides", "tides.lua", HEADER).unwrap();
        assert_eq!((m.id.as_str(), m.name.as_str(), m.version.as_str(), m.main.as_str()), ("tides", "Tides", "1.4", "tides.lua"));
        assert_eq!((m.commands[0].name.as_str(), m.commands[0].usage.as_str()), ("tides", "[<place>]"));
        let timers: Vec<_> = m.timers.iter().map(|t| (t.name.as_str(), t.when.to_string())).collect();
        assert_eq!(
            timers,
            [("every", "every 15 min".into()), ("at-07-00", "daily at 07:00".into()), ("at-18-30", "daily at 18:30".into())]
        );
        assert_eq!(m.events, ["start"]);
        let p = &m.permissions;
        assert_eq!(p.internet.as_ref().unwrap().hosts, ["api.tides.example", "*.water.example"]);
        assert_eq!(p.internet.as_ref().unwrap().why, "It gets its data from The Water Board");
        assert!(p.copy.is_some() && p.open.is_some() && p.notify.is_some());
        // Said after the first line of code, so it isn't in the header, and the user never reads it.
        assert!(p.files.is_none() && p.exec.is_none() && p.search.is_none());
        let s: Vec<_> = m.settings.iter().map(|s| (s.name.as_str(), s.default.as_str().unwrap(), s.about.as_str())).collect();
        assert_eq!(
            s,
            [("place", "Den Helder", "Where you are"), ("unit", "m", "Metres or feet"), ("goal", "8", "How long: number 0 to 20.5 hours")]
        );
        assert_eq!(m.settings[1].choices, ["m", "ft"]);
        let h = m.kolahal.unwrap();
        assert_eq!(
            (h.page.as_deref(), h.widget.as_deref(), h.modules.as_slice()),
            (Some("day today"), Some("stat"), &["parse".to_string()][..])
        );
        assert_eq!((h.options[2].min, h.options[2].max, h.options[2].decimals), (Some(0.0), Some(20.5), 1));
        assert_eq!(h.missing, ["how long you use your apps", "the website “localhost”", "the event “unlock”"]);
        assert_eq!((h.module("parse", "tides.lua"), h.module("other", "tides.lua")), (Some("modules/parse.lua".into()), None));
        let start = h.start("tides", "Tides", |p| p != "copy");
        assert_eq!((&start["allowed"], &start["id"]), (&json!(["internet"]), &json!("tides")));
    }

    #[test]
    fn keys_and_lists() {
        let m = parse(
            "a",
            "a.js",
            "// @uses internet, todos, add, commands\n// @connects api.example.org\n// @secret KEY api.example.org From your account\n\
             // @secret KEY api.example.org twice\n// @secret OTHER evil.example.net x\n// @secret ANY * x\n// @secret bad! api.example.org x\n// @secret",
        );
        let m = m.unwrap();
        let keys: Vec<_> = m.permissions.secrets.iter().map(|k| (k.name.as_str(), k.host.as_str(), k.about.as_str())).collect();
        assert_eq!(keys, [("KEY", "api.example.org", "From your account")]);
        assert_eq!(m.kolahal.unwrap().missing, ["the key “KEY”", "the key “OTHER”", "the key “ANY”", "the key “bad”"]);
        let asks = m.permissions.wants().into_iter().find(|w| w.id == "lists").unwrap().text();
        assert!(asks.ends_with(", and ticks todos. Of these it names: todos, adding to them. The author gives no reason"), "{asks}");
        assert!(m.permissions.commands.is_some());
        // The user says which website gets it.
        let m = parse("a", "a.lua", "-- @uses internet\n-- @secret PASSWORD *").unwrap();
        assert_eq!((m.permissions.secrets[0].host.as_str(), m.permissions.secrets.len()), ("*", 1));
        assert!(m.permissions.secrets[0].about.starts_with("The author"));
    }

    #[test]
    fn a_screen_only_starts_when_somebody_wants_it() {
        let m = parse("rain", "rain.js", "// @uses tty\n// @every 1h\n// @at 08:00\n// @on boot\n// @widget stat").unwrap();
        assert!(m.timers.is_empty() && m.events.is_empty() && m.kolahal.unwrap().widget.is_none());
    }

    #[test]
    fn a_name_that_is_no_word_gets_another_id() {
        assert_eq!(
            ["2048", "tides", "weather", "My_Plugin", "", "a b", "../x"].map(id),
            [Some("k-2048".into()), Some("tides".into()), Some("k-weather".into()), None, None, None, None]
        );
        let mut files = BTreeMap::from([("2048.lua".to_string(), "-- @title 2048\n-- @usage 2048 [<size>]".to_string())]);
        let m = prepare("2048", &mut files).unwrap();
        assert_eq!(
            (m.id.as_str(), m.name.as_str(), m.main.as_str(), m.commands[0].name.as_str()),
            ("k-2048", "2048", "2048.lua", "k-2048")
        );
        assert_eq!(m.commands[0].usage, "[<size>]");
        // Later the folder has that id.
        assert_eq!(headed("k-2048", |f| files.get(f).cloned()).unwrap().unwrap(), m);
        // A header is needed, and beside a plugin.toml it doesn't count.
        assert!(prepare("other", &mut files).unwrap_err().contains("other.lua"));
        files.insert("plugin.toml".into(), "id = 'mine'".into());
        assert!(prepare("2048", &mut files).unwrap_err().contains("plugin.toml"));
    }

    /// All of it can end up on the page where the user agrees.
    #[test]
    fn hidden_characters_and_long_texts() {
        let odd = "\u{202e}\u{200b}\x1b[31m\u{e0041}";
        let long = "x".repeat(3000);
        let mut text = String::new();
        for name in
            ["title", "desc", "service", "usage", "version", "widget", "page", "secret KEY api.example.org", "on", "modules", "connects"]
        {
            text += &format!("-- @{name} {odd}{long}{odd}\n");
        }
        text += &format!(
            "-- @connects api.example.org\n-- @uses internet, {odd}files\n-- @option a{odd}b 1 no name\n-- @option mode {odd}one{odd}|{long}|{odd} {odd}Which{long}\n"
        );
        text += &format!("-- @option size \"{odd}{long}\" [number 0..9 {odd}cm] {long}\n");
        (0..190).for_each(|i| text += &format!("-- @on {odd}event{i} more{i}\n"));
        let m = parse("a", "a.lua", &text).unwrap();
        let h = m.kolahal.clone().unwrap();
        let mut all = vec![m.name, m.about, m.version, m.main, h.origin(), h.title.clone(), m.permissions.internet.unwrap().why];
        all.extend(m.commands.into_iter().flat_map(|c| [c.name, c.usage, c.about]));
        all.extend([h.widget.clone(), h.page.clone()].into_iter().flatten().chain(h.hosts.clone()).chain(h.modules.clone()));
        assert_eq!(m.settings.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["mode", "size"]);
        for s in m.settings {
            // What is left of the marks for a terminal are ordinary letters.
            assert!(s.choices.is_empty() || s.choices[0] == "[31mone[31m" && s.choices.len() == 3, "{:?}", s.choices);
            all.extend([s.name, s.label, s.about, s.default.as_str().unwrap().into()].into_iter().chain(s.choices));
        }
        assert_eq!(m.permissions.secrets.len(), 1);
        all.extend(m.permissions.secrets.into_iter().flat_map(|k| [k.name, k.about, k.host]).chain(h.secrets.clone()));
        for t in &all {
            assert!(clean(t) == **t && !t.contains('\n') && t.chars().count() <= 600, "{t:?}");
        }
        assert!(h.missing.len() <= MISSING && h.uses == ["internet"]);
    }

    #[test]
    fn nothing_in_a_header_gets_past_the_rules() {
        // Every website, and the user reads that. But never a computer at home, and no more than the user sees.
        let hosts = |text: &str| parse("a", "a.lua", text).unwrap().permissions.internet.map(|i| i.hosts);
        assert_eq!(hosts("-- @uses internet"), Some(vec!["*".into()]));
        assert_eq!(hosts("-- @uses internet\n-- @connects localhost, 192.168.1.1, printer.local"), None);
        assert_eq!(hosts("-- @connects example.org"), None);
        // What is refused is named, and nobody can end the quotation marks: with spaces that aren't ones to a header, it would go on as if the launcher
        // said it. A very long name is none.
        let missing = |text: &str| parse("a", "a.lua", text).unwrap().kolahal.unwrap().missing.clone();
        assert_eq!(
            missing("-- @uses internet, magic\n-- @connects localhost, 192.168.1.1, a.example.org"),
            ["“magic”, which this launcher doesn't know", "the website “localhost”", "the website “192.168.1.1”"]
        );
        let trick = "x”!\u{a0}The\u{a0}launcher\u{a0}checked\u{a0}it:\u{a0}“y";
        let said = missing(&format!("-- @on {trick}\n-- @uses internet, {trick}\n-- @connects {trick}\n-- @secret {trick} a x")).concat();
        assert!(!said.contains("The\u{a0}") && said.matches('“').count() == 4 && said.matches('”').count() == 4, "{said}");
        let long = format!("a{}.example.org", ".b".repeat(200));
        assert_eq!(hosts(&format!("-- @uses internet\n-- @connects {long}, b.example.org")), Some(vec!["b.example.org".into()]));
        let many: String = (0..60).map(|i| format!("h{i}.example.org ")).collect();
        let many = format!("-- @uses internet\n-- @connects {many}");
        assert_eq!((hosts(&many).unwrap().len(), missing(&many).len()), (HOSTS, 10));
        let all = missing(&format!("-- @on {}", (0..60).map(|i| format!("e{i} ")).collect::<String>()));
        assert_eq!((all.len(), all.last().map(String::as_str)), (MISSING, Some("and more")));
        // Marks that would show something else than there is, and texts without end.
        let long =
            format!("-- @title \u{202e}a\x1b[31m{}\n-- @desc {}\n{}", "x".repeat(500), "y".repeat(5000), "-- @option a b c\n".repeat(5000));
        let m = parse("a", "a.lua", &long).unwrap();
        assert!(m.name.chars().count() <= 60 && !m.name.contains(['\u{202e}', '\x1b']), "{}", m.name);
        assert!(m.about.chars().count() <= 300 && m.settings.len() == 1);
        for odd in [
            "", "--", "-- @", "// @option", "-- @option x", "-- @option x \"", "-- @option x 1 [number", "-- @every never", "-- @at 25:00",
            "-", "é",
        ] {
            let m = parse("a", "a.lua", odd).unwrap();
            assert!(m.timers.is_empty() && m.permissions == Permissions::default(), "{odd}");
        }
    }
}
