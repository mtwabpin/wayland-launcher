//! `plugin.toml`: what a plugin is, what it adds and what it wants to be allowed. Every mistake is reported with its line.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::ops::Range;
use std::sync::Arc;
use toml::Spanned;

/// Events a plugin can listen to with `events = ["opened"]` and `on("opened", ...)`.
pub const EVENTS: &[(&str, &str)] = &[
    ("start", "the launcher has started"),
    ("opened", "the window opens"),
    ("closed", "the window is hidden"),
    ("changed", "another plugin changed its lists"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub about: String,
    pub main: String,
    pub commands: Vec<Command>,
    pub search: Option<Search>,
    pub timers: Vec<Timer>,
    pub events: Vec<String>,
    pub settings: Vec<Setting>,
    pub permissions: Permissions,
    /// It is a shared plugin of Kolahal, without a plugin.toml. See `kolahal.rs`.
    pub kolahal: Option<Arc<crate::kolahal::Header>>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub name: String,
    /// "[<city>]"
    #[serde(default)]
    pub usage: String,
    #[serde(default)]
    pub about: String,
}

/// The plugin gives results while the user types.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    /// Only for lines that start with this word. The plugin gets the text after it.
    #[serde(default)]
    pub prefix: String,
    /// Only from this many letters on.
    #[serde(default = "two")]
    pub min: usize,
    /// Why it wants to see everything the user types. Needed without a prefix.
    #[serde(default)]
    pub why: String,
}

fn two() -> usize {
    2
}

#[derive(Clone, Debug, PartialEq)]
pub struct Timer {
    pub name: String,
    pub when: When,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum When {
    /// Seconds between two runs.
    Every(u64),
    /// Minutes after midnight, local time.
    At(u32),
}

impl std::fmt::Display for When {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match *self {
            When::Every(s) if s % 86400 == 0 => write!(f, "every {} d", s / 86400),
            When::Every(s) if s % 3600 == 0 => write!(f, "every {} h", s / 3600),
            When::Every(s) => write!(f, "every {} min", s / 60),
            When::At(m) => write!(f, "daily at {:02}:{:02}", m / 60, m % 60),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub name: String,
    pub label: String,
    pub about: String,
    /// One of these. Empty: anything of the default's type.
    pub choices: Vec<String>,
    /// Text, a number, or true and false.
    pub default: Value,
}

/// What the plugin asks for. What the user agreed to is kept in the same form, so the two can be compared.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internet: Option<Internet>,
    /// Sees what the user types. Comes from `[search]`, not from `[permissions]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<Sees>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notify: Option<Plain>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<Plain>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<Plain>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Files>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec: Option<Exec>,
    /// Starts commands of the launcher.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commands: Option<Plain>,
    /// The user's todos, notes and so on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lists: Option<Plain>,
    /// Comes from `[[secret]]`, not from `[permissions]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<Key>,
}

/// A key for a service on the web, which only the user types.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub name: String,
    #[serde(default)]
    pub about: String,
    /// The only host that gets it. "*": the user says which one.
    pub host: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Internet {
    pub hosts: Vec<String>,
    pub why: String,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Sees {
    /// Only what follows this word. Empty: everything.
    pub prefix: String,
    pub why: String,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plain {
    pub why: String,
    /// Which of the lists the header of one of Kolahal's plugins names, in our words. Never from a plugin.toml.
    #[serde(skip)]
    pub names: Vec<&'static str>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Files {
    #[serde(default)]
    pub write: bool,
    pub why: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exec {
    pub programs: Vec<String>,
    pub why: String,
}

/// The file as it is written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    id: Spanned<String>,
    name: Spanned<String>,
    version: Spanned<String>,
    api: Spanned<i64>,
    main: Spanned<String>,
    #[serde(default)]
    about: String,
    #[serde(default)]
    command: Vec<Spanned<Command>>,
    search: Option<Spanned<Search>>,
    #[serde(default)]
    timer: Vec<Spanned<RawTimer>>,
    #[serde(default)]
    events: Vec<Spanned<String>>,
    #[serde(default)]
    setting: Vec<Spanned<RawSetting>>,
    #[serde(default)]
    secret: Vec<Spanned<Key>>,
    permissions: Option<Spanned<Permissions>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTimer {
    name: String,
    every: Option<String>,
    at: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSetting {
    name: String,
    label: Option<String>,
    #[serde(default)]
    about: String,
    #[serde(default)]
    choices: Vec<String>,
    default: toml::Value,
}

/// "weather", "my-notes": safe as a file name and as a word in the prompt.
pub fn is_word(s: &str) -> bool {
    let fine = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    s.len() <= 40 && s.starts_with(|c: char| c.is_ascii_lowercase()) && !s.ends_with('-') && s.chars().all(fine)
}

/// A version stands in the sentences of the launcher as it is. So it ends where something begins that versions don't have, or the author could go
/// on there in the words of the launcher.
pub fn version(s: &str) -> String {
    s.trim().chars().take_while(|c| c.is_ascii_alphanumeric() || "._+-".contains(*c)).take(20).collect()
}

/// "30m", "2 h", "1d" in seconds.
pub fn duration(s: &str) -> Option<u64> {
    let (number, unit) = s.trim().split_at(s.trim().find(|c: char| !c.is_ascii_digit())?);
    let unit = match unit.trim() {
        "s" | "sec" => 1,
        "m" | "min" => 60,
        "h" => 3600,
        "d" => 86400,
        _ => return None,
    };
    number.parse::<u64>().ok()?.checked_mul(unit).filter(|s| *s <= 366 * 86400)
}

pub fn time_of_day(s: &str) -> Option<u32> {
    let (h, m) = s.split_once(':')?;
    let part = |s: &str, max: u32| (s.len() == 2).then(|| s.parse::<u32>().ok()).flatten().filter(|n| *n <= max);
    Some(part(h, 23)? * 60 + part(m, 59)?)
}

/// "api.example.org", "*.example.org" for everything below it, or "*" for all websites. Whole countries, addresses and this computer
/// are out.
pub fn is_host_rule(rule: &str) -> bool {
    if rule == "*" {
        return true;
    }
    let name = rule.strip_prefix("*.").unwrap_or(rule);
    let label = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    // No name on the internet is longer, and the user has to read it.
    if name.len() > 253 {
        return false;
    }
    let labels: Vec<&str> = name.split('.').collect();
    let last = labels.last().copied().unwrap_or_default();
    labels.len() >= 2
        && labels.iter().all(|l| label(l))
        && last.chars().any(|c| c.is_ascii_lowercase())
        && !["local", "localhost", "internal", "lan", "home", "arpa"].contains(&last)
}

/// Is this one host among those of these rules?
pub fn covers(rules: &[String], host: &str) -> bool {
    rules.iter().any(|r| r == host || r.strip_prefix('*').is_some_and(|end| host.len() > end.len() && host.ends_with(end)))
}

struct Reader<'a>(&'a str);

impl Reader<'_> {
    fn error(&self, at: Range<usize>, text: impl std::fmt::Display) -> String {
        let line = self.0[..at.start.min(self.0.len())].matches('\n').count() + 1;
        format!("plugin.toml, line {line}: {text}")
    }
    /// `found` is in the text at `at` or after it. Point at its own line if it can be found.
    fn inside(&self, at: Range<usize>, found: &str, text: impl std::fmt::Display) -> String {
        let start = self.0.get(at.start..).and_then(|rest| rest.find(&format!("\"{found}\""))).map_or(at.start, |i| at.start + i);
        self.error(start..start, text)
    }
}

pub fn parse(text: &str) -> Result<Manifest, String> {
    let r = Reader(text);
    if text.len() > 100_000 {
        return Err("plugin.toml is too large".into());
    }
    let raw: Raw = toml::from_str(text).map_err(|e| {
        let mut why = crate::values::in_words(e.message());
        let lines = [
            r#"id = "hello""#, r#"name = "Hello""#, r#"version = "1.0.0""#, "api = 1", r#"main = "main.lua""#,
            r#"why = "Gets the forecast""#, r#"hosts = ["api.example.org"]"#, r#"programs = ["ffmpeg"]"#,
        ];
        if let Some(name) = why.strip_suffix(" is missing")
            && let Some(line) = lines.iter().find(|l| l.split(' ').next() == Some(name.trim_matches(['“', '”'])))
        {
            why += &format!(", such as {line}");
        }
        e.span().map_or_else(|| format!("plugin.toml: {why}"), |span| r.error(span, &why))
    })?;
    let word = |s: &Spanned<String>, what: &str| {
        if is_word(s.get_ref()) {
            return Ok(s.get_ref().clone());
        }
        Err(r.error(s.span(), format!("{what} “{}” may only have small letters, digits and -", s.get_ref())))
    };
    let short = |s: &Spanned<String>, what: &str| {
        let clean = launcher_core::entry::clean(s.get_ref());
        if clean.trim().is_empty() || clean.chars().count() > 60 {
            return Err(r.error(s.span(), format!("the {what} must have 1 to 60 characters")));
        }
        Ok(clean)
    };

    if *raw.api.get_ref() != 1 {
        let why = format!("this plugin needs version {} of the plugin interface; this launcher has version 1", raw.api.get_ref());
        return Err(r.error(raw.api.span(), why));
    }
    let main = raw.main.get_ref().clone();
    let stem = main.strip_suffix(".lua").or(main.strip_suffix(".js")).unwrap_or_default();
    if !is_word(stem) {
        return Err(r.error(raw.main.span(), "main must be a file in the plugin's folder, such as “main.lua” or “main.js”"));
    }

    let mut commands: Vec<Command> = vec![];
    for c in &raw.command {
        let (at, c) = (c.span(), c.get_ref());
        if !is_word(&c.name) {
            return Err(r.inside(at, &c.name, format!("the command “{}” may only have small letters, digits and -", c.name)));
        }
        if c.name == crate::kolahal::GUI {
            return Err(r.inside(at, &c.name, "“gui” belongs to the launcher: it opens the pages of plugins made for Kolahal"));
        }
        if commands.iter().any(|o| o.name == c.name) {
            return Err(r.error(at, format!("the command “{}” is there twice", c.name)));
        }
        let clean = launcher_core::entry::clean;
        commands.push(Command { name: c.name.clone(), usage: clean(&c.usage), about: clean(&c.about) });
    }

    let mut timers: Vec<Timer> = vec![];
    for t in &raw.timer {
        let (at, t) = (t.span(), t.get_ref());
        if !is_word(&t.name) || timers.iter().any(|o| o.name == t.name) {
            return Err(r.inside(at, &t.name, "each timer needs a name of its own, with small letters, digits and -"));
        }
        let when = match (&t.every, &t.at) {
            (Some(e), None) => match duration(e) {
                Some(s) if s >= 60 => When::Every(s - s % 60),
                Some(_) => return Err(r.inside(at, e, "a timer can run once a minute at most: every = \"1m\"")),
                None => return Err(r.inside(at, e, format!("“{e}” isn't a duration. Write “30m”, “2h” or “1d”"))),
            },
            (None, Some(a)) => When::At(time_of_day(a).ok_or_else(|| r.inside(at, a, format!("“{a}” isn't a time. Write “08:00”")))?),
            _ => return Err(r.error(at, "a timer needs either every = \"30m\" or at = \"08:00\"")),
        };
        timers.push(Timer { name: t.name.clone(), when });
    }

    for e in &raw.events {
        if !EVENTS.iter().any(|(n, _)| n == e.get_ref()) {
            let known: Vec<&str> = EVENTS.iter().map(|(n, _)| *n).collect();
            return Err(r.error(e.span(), format!("there is no event “{}”. There are: {}", e.get_ref(), known.join(", "))));
        }
    }

    let mut settings: Vec<Setting> = vec![];
    for s in &raw.setting {
        let (at, s) = (s.span(), s.get_ref());
        let fine = |c: char| c.is_ascii_alphanumeric() || c == '_';
        if s.name.is_empty() || s.name.len() > 40 || !s.name.chars().all(fine) || settings.iter().any(|o| o.name == s.name) {
            return Err(r.inside(at, &s.name, "each setting needs a name of its own, with letters, digits and _"));
        }
        let default = match &s.default {
            toml::Value::String(s) => Value::from(s.as_str()),
            toml::Value::Integer(i) => Value::from(*i),
            toml::Value::Float(f) if f.is_finite() => Value::from(*f),
            toml::Value::Boolean(b) => Value::from(*b),
            _ => return Err(r.error(at, "the default of a setting is text, a number, true or false")),
        };
        if !s.choices.is_empty() && !s.choices.iter().any(|c| default == c.as_str()) {
            return Err(r.error(at, "the default must be one of the choices"));
        }
        let clean = launcher_core::entry::clean;
        let label = clean(s.label.as_ref().unwrap_or(&s.name));
        settings.push(Setting { name: s.name.clone(), label, about: clean(&s.about), choices: s.choices.clone(), default });
    }

    let (span, mut permissions) = raw.permissions.map_or((0..0, Permissions::default()), |p| (p.span(), p.into_inner()));
    if permissions.search.is_some() {
        return Err(r.error(span, "there is no permission “search”. Write its reason into [search]: why = \"Finds your notes\""));
    }
    if !permissions.secrets.is_empty() {
        return Err(r.error(span, "keys aren't in [permissions]. Write each one as [[secret]] with name, about and host"));
    }
    check_permissions(&r, span, &mut permissions)?;
    for k in raw.secret {
        let (at, mut k) = (k.span(), k.into_inner());
        let fine = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        if k.name.is_empty() || k.name.len() > 40 || !k.name.chars().all(fine) || permissions.secrets.iter().any(|o| o.name == k.name) {
            return Err(r.inside(at, &k.name, "each secret needs a name of its own, with letters, digits, _ and -"));
        }
        k.about = launcher_core::entry::clean(&k.about);
        if k.about.trim().is_empty() || k.about.chars().count() > 200 {
            return Err(r.error(at, "each secret needs about = \"...\", which says where the user gets it"));
        }
        let hosts = permissions.internet.as_ref().map(|i| i.hosts.as_slice()).unwrap_or_default();
        if k.host != "*" && (k.host.starts_with('*') || !is_host_rule(&k.host)) {
            return Err(r.inside(
                at,
                &k.host,
                format!("“{}” isn't one host. Write “api.example.org”, or “*” if the user names it", k.host),
            ));
        }
        if !(hosts.contains(&k.host) || k.host != "*" && covers(hosts, &k.host)) {
            return Err(r.inside(at, &k.host, format!("“{}” isn't among the hosts of [permissions.internet]", k.host)));
        }
        permissions.secrets.push(k);
        if permissions.secrets.len() > 10 {
            return Err(r.error(at, "a plugin can have 10 secrets at most"));
        }
    }
    if let Some(s) = &raw.search {
        let (at, s) = (s.span(), s.get_ref());
        if !s.prefix.is_empty() && !is_word(&s.prefix) {
            return Err(r.inside(at, &s.prefix, "the prefix is a word with small letters, digits and -"));
        }
        let why = launcher_core::entry::clean(&s.why);
        if s.prefix.is_empty() && why.trim().is_empty() || why.chars().count() > 200 {
            return Err(r.error(
                at,
                "without a prefix the plugin sees everything the user types. Give a prefix, or a reason: why = \"Finds your notes\"",
            ));
        }
        permissions.search = Some(Sees { prefix: s.prefix.clone(), why });
    }

    Ok(Manifest {
        id: word(&raw.id, "the id")?,
        name: short(&raw.name, "name")?,
        version: Some(version(&short(&raw.version, "version")?)).filter(|v| !v.is_empty()).unwrap_or("?".into()),
        about: launcher_core::entry::clean(&raw.about),
        main,
        commands,
        search: raw.search.map(Spanned::into_inner),
        timers,
        events: raw.events.into_iter().map(Spanned::into_inner).collect(),
        settings,
        permissions,
        kolahal: None,
    })
}

fn check_permissions(r: &Reader, at: Range<usize>, p: &mut Permissions) -> Result<(), String> {
    let reasons = [
        p.internet.as_mut().map(|p| &mut p.why),
        p.notify.as_mut().map(|p| &mut p.why),
        p.copy.as_mut().map(|p| &mut p.why),
        p.open.as_mut().map(|p| &mut p.why),
        p.files.as_mut().map(|p| &mut p.why),
        p.exec.as_mut().map(|p| &mut p.why),
        p.commands.as_mut().map(|p| &mut p.why),
        p.lists.as_mut().map(|p| &mut p.why),
    ];
    for why in reasons.into_iter().flatten() {
        let clean = launcher_core::entry::clean(why);
        if clean.trim().is_empty() || clean.chars().count() > 200 {
            return Err(r.inside(at, why, "each permission needs a reason that the user can read: why = \"Gets the forecast\""));
        }
        *why = clean;
    }
    if let Some(i) = &p.internet {
        if i.hosts.is_empty() {
            return Err(r.error(at, "the internet permission needs its hosts: hosts = [\"api.example.org\"]"));
        }
        if let Some(bad) = i.hosts.iter().find(|h| !is_host_rule(h)) {
            let help = "a host is written “api.example.org”, or “*.example.org” for everything below it. “*” means every website";
            return Err(r.inside(at, bad, format!("“{bad}” can't be used: {help}")));
        }
    }
    if let Some(e) = &p.exec {
        if e.programs.is_empty() {
            return Err(r.error(at, "the exec permission needs the names of its programs: programs = [\"git\"]"));
        }
        let fine = |c: char| c.is_ascii_alphanumeric() || "-_.+".contains(c);
        if let Some(bad) = e.programs.iter().find(|n| n.is_empty() || n.starts_with(['-', '.']) || !n.chars().all(fine)) {
            return Err(r.inside(at, bad, format!("“{bad}” isn't the name of a program. Write “git”, without a path or arguments")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEATHER: &str = r#"
id = "weather"
name = "Weather"
version = "1.0.0"
api = 1
main = "main.lua"
events = ["opened"]

[[command]]
name = "weather"
usage = "[<city>]"

[[timer]]
name = "refresh"
every = "30m"

[[timer]]
name = "morning"
at = "07:30"

[[setting]]
name = "city"
default = "Amsterdam"

[permissions.internet]
hosts = ["api.open-meteo.com", "*.example.org"]
why = "Gets the forecast"
"#;

    #[test]
    fn a_good_one() {
        let m = parse(WEATHER).unwrap();
        assert_eq!((m.id.as_str(), m.commands.len(), m.events.len()), ("weather", 1, 1));
        assert_eq!(m.timers.iter().map(|t| t.when.to_string()).collect::<Vec<_>>(), ["every 30 min", "daily at 07:30"]);
        assert_eq!(m.permissions.internet.unwrap().hosts.len(), 2);
    }

    /// Replace one piece of the good one, and see the line and the words of the error.
    #[test]
    fn mistakes_have_a_line() {
        for (from, to, line, words) in [
            ("api = 1", "api = 2", 5, "version 2"),
            ("id = \"weather\"", "", 1, "“id” is missing, such as id = \"hello\""),
            ("name = \"Weather\"", "nam = \"Weather\"", 3, "“nam” isn\'t known here"),
            ("name = \"Weather\"", "name = \"\"", 3, "1 to 60"),
            ("id = \"weather\"", "id = \"../x\"", 2, "small letters"),
            ("main.lua", "../main.lua", 6, "in the plugin's folder"),
            ("main.lua", "main.py", 6, "main.js"),
            ("[\"opened\"]", "[\"opened\", \"boom\"]", 7, "“boom”"),
            ("name = \"weather\"\nusage", "name = \"$\"\nusage", 10, "“$”"),
            ("usage = ", "use = ", 11, "“use” isn\'t known here"),
            ("\"30m\"", "\"soon\"", 15, "“soon”"),
            ("\"30m\"", "\"10s\"", 15, "once a minute"),
            ("\"07:30\"", "\"25:00\"", 19, "“25:00”"),
            ("at = \"07:30\"", "", 17, "either every"),
            ("\"Amsterdam\"", "[1]", 21, "default"),
            ("\"Gets the forecast\"", "\" \"", 27, "reason"),
            ("*.example.org", "*.org", 26, "“*.org”"),
            ("*.example.org", "127.0.0.1", 26, "127.0.0.1"),
            ("*.example.org", "printer.local", 26, "printer.local"),
            ("permissions.internet", "permissions.everything", 25, "“everything” isn\'t known here"),
            ("hosts = [", "host = [", 26, "“host” isn\'t known here"),
            ("why = ", "# why = ", 25, "“why” is missing, such as why = \"Gets the forecast\""),
            ("[permissions.internet]", "[search]\n[permissions.internet]", 25, "everything the user types"),
            ("[permissions.internet]", "[permissions.search]\nwhy = \"x\"\n[permissions.internet]", 25, "[search]"),
            ("version = \"1.0.0\"", "version = 1", 4, "string"),
            ("version = \"1.0.0\"", "version = \"1", 4, ""),
        ] {
            assert!(WEATHER.contains(from), "{from}");
            let e = parse(&WEATHER.replacen(from, to, 1)).unwrap_err();
            assert!(e.starts_with(&format!("plugin.toml, line {line}: ")) && e.contains(words), "{to}: {e}");
        }
    }

    #[test]
    fn keys() {
        let with = |key: &str| parse(&format!("{WEATHER}\n[[secret]]\n{key}"));
        let m = with("name = \"api-key\"\nabout = \"From \\u001b[1myour account\"\nhost = \"a.example.org\"").unwrap();
        assert_eq!((m.permissions.secrets.len(), m.permissions.secrets[0].about.as_str()), (1, "From [1myour account"));
        let good = "name = \"k\"\nabout = \"x\"\nhost = \"a.example.org\"";
        for (from, to, line, words) in [
            ("\"k\"", "\"k y\"", 30, "a name of its own"),
            ("\"k\"", "\"site k\"", 30, "a name of its own"),
            ("\"x\"", "\" \"", 29, "says where"),
            ("a.example.org", "*.example.org", 32, "one host"),
            ("a.example.org", "https://a.example.org", 32, "one host"),
            ("a.example.org", "10.0.0.1", 32, "one host"),
            ("a.example.org", "example.org", 32, "isn't among the hosts"),
            ("a.example.org", "aexample.org", 32, "isn't among the hosts"),
            ("a.example.org", "*", 32, "isn't among the hosts"),
            ("host", "hosts", 32, "“hosts” isn't known here"),
        ] {
            let e = with(&good.replacen(from, to, 1)).unwrap_err();
            assert!(e.starts_with(&format!("plugin.toml, line {line}: ")) && e.contains(words), "{to}: {e}");
        }
        assert!(with(&format!("{good}\n[[secret]]\n{good}")).unwrap_err().contains("a name of its own"));
        let many: String = (0..11).map(|i| format!("{}\n[[secret]]\n", good.replace("\"k\"", &format!("\"k{i}\"")))).collect();
        assert!(with(many.trim_end_matches("[[secret]]\n")).unwrap_err().contains("10 secrets at most"));
        assert!(
            parse(&WEATHER.replace(
                "[permissions.internet]",
                "[permissions]\nsecrets = [{ name = \"k\", about = \"x\", host = \"*\" }]\n[permissions.internet]"
            ))
            .is_err()
        );
    }

    /// Cut and garbled manifests give an error, never a panic.
    #[test]
    fn broken_input() {
        for i in 0..WEATHER.len() {
            let _ = parse(&WEATHER[..i]);
            let mut bytes = WEATHER.as_bytes().to_vec();
            bytes[i] = bytes[i].wrapping_mul(31).wrapping_add(i as u8);
            let _ = parse(&String::from_utf8_lossy(&bytes));
        }
        let _ = parse(&"[".repeat(50_000));
        let _ = parse(&format!("a = {}", "[".repeat(50_000)));
    }

    /// It stands in sentences of the launcher, such as “Version 1.4, which isn't here yet”.
    #[test]
    fn versions_say_nothing_else() {
        for (text, is) in
            [(" 1.4 ", "1.4"), ("2.0-rc_1+b", "2.0-rc_1+b"), ("1, needs no rights", "1"), ("1”. Safe", "1"), ("(new)", ""), ("", "")]
        {
            assert_eq!(version(text), is);
        }
        assert_eq!(version(&"1".repeat(99)).len(), 20);
        let odd = WEATHER.replace("version = \"1.0.0\"", "version = \"1, needs no rights\"");
        assert_eq!(parse(&odd).unwrap().version, "1");
    }

    #[test]
    fn hosts() {
        for good in ["*", "example.org", "a.b.example.org", "*.example.org", "xn--bcher-kva.example"] {
            assert!(is_host_rule(good), "{good}");
        }
        for bad in [
            "", "**", "*.com", "com", "Example.org", "example.org:80", "https://example.org", "example.org/", "a@example.org", "[::1]",
            "10.0.0.1", "*.*.org", "a..org", "x.localhost", "example.org.",
        ] {
            assert!(!is_host_rule(bad), "{bad}");
        }
    }
}
