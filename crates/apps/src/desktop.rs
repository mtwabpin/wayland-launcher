//! Desktop entries: finding the files and reading them, by the freedesktop Desktop Entry Specification 1.5.
use crate::env::Env;
use crate::{exec, file};
use launcher_core::entry::clean;
use std::collections::{HashMap, HashSet};
use std::fs::{self, Metadata};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// For each data folder on its own, so that a strange one can't take the room of the others: files and folders looked at, and folders opened.
const MAX_LOOKS: usize = 10_000;
const MAX_FOLDERS: usize = 500;
/// Longer names and too many keywords only slow the search down.
const MAX_TEXT: usize = 300;
const MAX_KEYWORDS: usize = 200;
/// Longer lists of actions don't fit a menu, and longer lines, paths and names of icons aren't meant to be used.
const MAX_ACTIONS: usize = 30;
/// Players and office programs name hundreds.
const MAX_TYPES: usize = 1000;
const MAX_VALUE: usize = 10_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// "firefox.desktop", or "kde-foo.desktop" for kde/foo.desktop.
    pub id: String,
    pub file: PathBuf,
    /// As shown: translated, on one line, without control characters.
    pub name: String,
    pub generic: String,
    pub comment: String,
    /// Also holds the untranslated name.
    pub keywords: Vec<String>,
    pub icon: String,
    /// The command line, still as text: `exec::parse` has accepted it.
    pub exec: String,
    pub dir: String,
    pub terminal: bool,
    pub actions: Vec<DesktopAction>,
    /// False for helpers that only open files or links, and for apps of other desktops.
    pub shown: bool,
    /// What it opens: "text/plain", "x-scheme-handler/https".
    pub types: Vec<String>,
    /// The app id its windows have, when that isn't its own id.
    pub window: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DesktopAction {
    pub id: String,
    pub name: String,
    pub exec: String,
}

/// What decides whether and how an entry is shown.
pub struct Session {
    /// From XDG_CURRENT_DESKTOP.
    pub desktops: Vec<String>,
    /// "de_DE@euro", "de_DE", "de@euro", "de": the best first.
    pub locales: Vec<String>,
    /// The folders of PATH, for TryExec.
    pub path: Vec<PathBuf>,
}

impl Session {
    pub fn new(env: &Env) -> Session {
        let set = |name: &str| env.text(name);
        let locale = set("LC_ALL").or_else(|| set("LC_MESSAGES")).or_else(|| set("LANG")).unwrap_or_default();
        let mut locales = vec![];
        if locale != "C" && locale != "POSIX" && !locale.starts_with("C.") {
            set("LANGUAGE").iter().flat_map(|l| l.split(':')).for_each(|l| locales.extend(variants(l)));
            locales.extend(variants(&locale));
        }
        Session {
            desktops: set("XDG_CURRENT_DESKTOP").iter().flat_map(|d| d.split(':')).map(String::from).collect(),
            locales,
            path: env.dirs("PATH", ""),
        }
    }
}

fn variants(locale: &str) -> Vec<String> {
    let (rest, modifier) = locale.split_once('@').map_or((locale, None), |(r, m)| (r, Some(m)));
    let rest = rest.split('.').next().unwrap_or_default();
    let lang = rest.split('_').next().unwrap_or_default();
    let mut out = vec![];
    for base in [rest, lang] {
        out.extend(modifier.map(|m| format!("{base}@{m}")));
        out.push(base.to_string());
    }
    out.retain(|l| !l.is_empty() && !l.starts_with('@'));
    out.dedup();
    out
}

/// XDG_DATA_HOME, then XDG_DATA_DIRS: the first folder that has an entry wins.
pub fn data_dirs(env: &Env) -> Vec<PathBuf> {
    let mut all = vec![env.dir("XDG_DATA_HOME", ".local/share")];
    all.extend(env.dirs("XDG_DATA_DIRS", "/usr/local/share:/usr/share"));
    // The same folder often comes more than once on NixOS, also under other names.
    let mut seen = HashSet::new();
    all.retain(|p| fs::metadata(p).is_ok_and(|m| seen.insert((m.dev(), m.ino()))));
    all
}

/// What changes when somebody replaces or edits a file. On NixOS all times are 1970, so the inode counts too.
pub type Stamp = (u64, u64, i64, i64, u64);

/// A desktop file.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub id: String,
    pub file: PathBuf,
    stamp: Stamp,
}

/// All desktop files, those of the most important folder first.
pub fn find(data_dirs: &[PathBuf]) -> Vec<Found> {
    let mut out = vec![];
    for dir in data_dirs {
        let mut walk = Walk { seen: HashSet::new(), looks: 0, out: &mut out };
        let dir = dir.join("applications");
        if let Ok(m) = fs::metadata(&dir) {
            walk.folder(&dir, &m, "");
        }
    }
    out
}

struct Walk<'a> {
    /// The folders so far. A link back to one of them would go round for ever, and every round gives all files once more under another id.
    seen: HashSet<(u64, u64)>,
    looks: usize,
    out: &'a mut Vec<Found>,
}

impl Walk<'_> {
    fn folder(&mut self, dir: &Path, m: &Metadata, prefix: &str) {
        if self.seen.len() >= MAX_FOLDERS || !self.seen.insert((m.dev(), m.ino())) {
            return;
        }
        let mut list: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().take(MAX_LOOKS - self.looks).map(|e| e.path()).collect();
        self.looks += list.len();
        list.sort(); // Two files can get the same id: always take the same one.
        let mut folders = vec![];
        for path in list {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
            let entry = name.ends_with(".desktop");
            if !entry && name.contains('.') {
                continue;
            }
            let Ok(m) = fs::metadata(&path) else { continue }; // A link to nowhere.
            if m.is_dir() {
                folders.push((format!("{prefix}{name}-"), path, m));
            } else if entry && file::fits(&m, file::LARGEST) {
                self.out.push(Found { id: format!("{prefix}{name}"), stamp: stamp(&m), file: path });
            }
        }
        // The files of this folder come first: they are more likely real than what is somewhere below.
        for (prefix, path, m) in folders {
            self.folder(&path, &m, &prefix);
        }
    }
}

pub fn stamp(m: &Metadata) -> Stamp {
    (m.dev(), m.ino(), m.mtime().wrapping_mul(1_000_000_000).wrapping_add(m.mtime_nsec()), m.ctime(), m.len())
}

/// The installed apps. A file that is marked as deleted also hides the ones with the same id in later folders. A broken one doesn't.
pub fn load(found: &[Found], session: &Session) -> Vec<App> {
    let mut seen = HashSet::new();
    let mut apps = vec![];
    for f in found {
        if seen.contains(&f.id) {
            continue;
        }
        let Ok(text) = file::read(&f.file) else { continue };
        match read(&text, session) {
            Ok(app) => {
                seen.insert(&f.id);
                apps.extend(app.map(|app| App { id: f.id.clone(), file: f.file.clone(), ..app }));
            }
            Err(why) => launcher_core::complain(format!("skipped {}: {why}", f.file.display())),
        }
    }
    apps
}

pub type Group<'a> = HashMap<&'a str, &'a str>;

/// The groups of a desktop entry, and of all files that look like one. What makes no sense is left out.
pub fn groups(text: &str) -> HashMap<&str, Group<'_>> {
    let mut groups: HashMap<&str, Group> = HashMap::new();
    let mut current = None;
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|l| !l.starts_with('#')) {
        if let Some(name) = line.strip_prefix('[') {
            current = name.strip_suffix(']').map(|name| groups.entry(name).or_default());
        } else if let (Some((key, value)), Some(group)) = (line.split_once('='), &mut current) {
            group.insert(key.trim_end(), value.trim_start());
        }
    }
    groups
}

/// One file. None: a valid entry, but not of an app that can be started here.
pub fn read(text: &str, session: &Session) -> Result<Option<App>, String> {
    let groups = groups(text);
    let main = groups.get("Desktop Entry").ok_or("no [Desktop Entry] group")?;
    let is = |key: &str| main.get(key).is_some_and(|v| *v == "true");
    let kind = main.get("Type").copied().unwrap_or("Application"); // Required, but some leave it out.
    if is("Hidden") || kind != "Application" {
        return Ok(None);
    }
    if let Some(program) = main.get("TryExec").map(|v| text_value(v)).filter(|v| !v.is_empty())
        && exec::find(&program, &session.path).is_err()
    {
        return Ok(None);
    }
    let short = |text: &str| clean(text).trim().chars().take(MAX_TEXT).collect::<String>();
    let shown = |group: &Group, key: &str| short(&localised(group, key, session).unwrap_or_default());
    let command = |group: &Group| {
        let exec = text_value(group.get("Exec").ok_or("no Exec line")?);
        if exec.len() > MAX_VALUE {
            return Err("the Exec line is too long".into());
        }
        exec::parse(&exec).map(|_| exec)
    };
    let name = shown(main, "Name");
    if name.is_empty() {
        return Err("no Name".into());
    }
    let mut keywords: Vec<String> =
        localised_raw(main, "Keywords", session).map_or(vec![], list).iter().take(MAX_KEYWORDS).map(|k| short(k)).collect();
    let untranslated = short(&main.get("Name").map(|n| text_value(n)).unwrap_or_default());
    if untranslated != name {
        keywords.push(untranslated);
    }
    keywords.retain(|k| !k.is_empty());
    let mut ids = HashSet::new();
    let actions = main.get("Actions").map_or(vec![], |a| list(a)).into_iter().filter(|id| ids.insert(id.clone())).filter_map(|id| {
        let group = groups.get(format!("Desktop Action {id}").as_str())?;
        let name = Some(shown(group, "Name")).filter(|n| !n.is_empty())?;
        Some(DesktopAction { name, exec: command(group).ok()?, id })
    });
    Ok(Some(App {
        generic: shown(main, "GenericName"),
        comment: shown(main, "Comment"),
        icon: localised(main, "Icon", session).filter(|i| i.len() <= MAX_VALUE).unwrap_or_default(),
        exec: command(main)?,
        dir: main.get("Path").map(|p| text_value(p)).unwrap_or_default(),
        terminal: is("Terminal"),
        shown: !is("NoDisplay") && wanted(main, session),
        types: main.get("MimeType").map_or(vec![], |m| list(m)).into_iter().take(MAX_TYPES).collect(),
        window: main.get("StartupWMClass").map(|w| short(w)).unwrap_or_default(),
        actions: actions.take(MAX_ACTIONS).collect(),
        name,
        keywords,
        ..App::default()
    }))
}

/// The first desktop named in either list decides. Without one, OnlyShowIn means no.
fn wanted(main: &Group, session: &Session) -> bool {
    let names = |key: &str| main.get(key).map(|v| list(v));
    let (only, not) = (names("OnlyShowIn"), names("NotShowIn").unwrap_or_default());
    for d in &session.desktops {
        if only.as_ref().is_some_and(|o| o.contains(d)) {
            return true;
        }
        if not.contains(d) {
            return false;
        }
    }
    only.is_none()
}

fn localised_raw<'a>(group: &Group<'a>, key: &str, session: &Session) -> Option<&'a str> {
    let translated = session.locales.iter().find_map(|l| group.get(format!("{key}[{l}]").as_str()));
    translated.or_else(|| group.get(key)).copied()
}

fn localised(group: &Group, key: &str, session: &Session) -> Option<String> {
    localised_raw(group, key, session).map(text_value)
}

fn unescape(c: char) -> Option<char> {
    Some(match c {
        's' => ' ',
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        '\\' => '\\',
        _ => return None,
    })
}

fn text_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match (c, c == '\\') {
            (_, false) => out.push(c),
            _ => match chars.next() {
                Some(e) => match unescape(e) {
                    Some(c) => out.push(c),
                    None => out.extend(['\\', e]),
                },
                None => out.push('\\'),
            },
        }
    }
    out
}

pub fn list(raw: &str) -> Vec<String> {
    let (mut out, mut item) = (vec![], String::new());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match c {
            ';' => out.push(std::mem::take(&mut item)),
            '\\' => match chars.next() {
                Some(';') => item.push(';'),
                Some(e) => match unescape(e) {
                    Some(c) => item.push(c),
                    None => item.extend(['\\', e]),
                },
                None => item.push('\\'),
            },
            _ => item.push(c),
        }
    }
    out.push(item);
    out.retain(|i| !i.trim().is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(locales: &[&str], desktops: &str) -> Session {
        Session {
            locales: locales.iter().map(|l| l.to_string()).collect(),
            desktops: desktops.split(':').filter(|d| !d.is_empty()).map(String::from).collect(),
            path: vec!["/nowhere".into()],
        }
    }

    const FULL: &str = "\u{feff}# made for this test\n[Desktop Entry]\nType = Application\nName=Files\nName[de]=Dateien\\tzwei\nName[de_AT]=Dateien AT\n\
        GenericName=File manager\nKeywords=folder;a\\;b;;\nKeywords[de]=Ordner;\nIcon=files\nExec=files --new %U\nActions=new;missing;broken;\n\
        Path=/opt/my\\sfiles\nTerminal=true\nnonsense line\n[Desktop Action new]\nName=New window\nName[de]=Neues Fenster\nExec=files --new-window\n\
        [Desktop Action broken]\nName=Broken\nExec=files \"open\n[Other]\nName=not this\n";

    #[test]
    fn reads_an_entry() {
        let app = read(FULL, &session(&["de_DE", "de"], "")).unwrap().unwrap();
        assert_eq!((app.name.as_str(), app.generic.as_str(), app.icon.as_str()), ("Dateien    zwei", "File manager", "files"));
        assert_eq!(app.keywords, ["Ordner", "Files"]);
        assert_eq!((app.exec.as_str(), app.dir.as_str(), app.terminal), ("files --new %U", "/opt/my files", true));
        let actions: Vec<_> = app.actions.iter().map(|a| (a.id.as_str(), a.name.as_str(), a.exec.as_str())).collect();
        assert_eq!(actions, [("new", "Neues Fenster", "files --new-window")]);
        let app = read(FULL, &session(&[], "")).unwrap().unwrap();
        assert_eq!((app.name.as_str(), app.keywords.len(), app.keywords[1].as_str()), ("Files", 2, "a;b"));
    }

    #[test]
    fn hides_what_it_should() {
        let shown = |extra: &str, desktops| {
            read(&format!("[Desktop Entry]\nName=A\nExec=a\n{extra}"), &session(&[], desktops)).unwrap().is_some_and(|a| a.shown)
        };
        assert!(shown("", "") && shown("NoDisplay=false\nHidden=false", ""));
        for hidden in ["Hidden=true", "NoDisplay=true", "Type=Link", "TryExec=/nowhere/a", "TryExec=not-installed", "OnlyShowIn=KDE;"] {
            assert!(!shown(hidden, "umbriel"), "{hidden}");
        }
        assert!(shown("TryExec=/bin/sh", "") && shown("OnlyShowIn=KDE;umbriel;", "umbriel:wlroots") && shown("NotShowIn=KDE;", "umbriel"));
        assert!(!shown("NotShowIn=KDE;umbriel", "umbriel"));
        // The specification: the first desktop that is in either list decides.
        assert!(shown("OnlyShowIn=A;\nNotShowIn=B;", "A:B") && !shown("OnlyShowIn=A;\nNotShowIn=B;", "B:A"));
    }

    #[test]
    fn broken_files_are_errors_not_panics() {
        for text in [
            "", "Name=A", "[Desktop Entry", "[Desktop Entry]\nExec=a", "[Desktop Entry]\nName=A", "[Desktop Entry]\nName= \nExec=a",
            "[Desktop Entry]\nName=A\nExec=a \"b", "[Desktop Entry]\nName=A\nExec=", "[Desktop Entry]\nName=A\nExec=a %x", "\0\0\0=\0",
        ] {
            assert!(read(text, &session(&[], "")).is_err(), "{text:?}");
        }
        // Every beginning of a good file, and every single byte changed.
        let bytes = FULL.as_bytes();
        for i in 0..bytes.len() {
            let _ = read(&String::from_utf8_lossy(&bytes[..i]), &session(&["de"], "x"));
            for b in [0, b'\\', b'[', b']', b';', b'=', b'\n', b'"', b'%', 0xff] {
                let mut copy = bytes.to_vec();
                copy[i] = b;
                let _ = read(&String::from_utf8_lossy(&copy), &session(&["de"], "x"));
            }
        }
    }

    #[test]
    fn long_and_repeated_values_stay_small() {
        let read = |text: String| read(&format!("[Desktop Entry]\nName=A\n{text}"), &session(&[], ""));
        let many = |of: &str| of.repeat(10_000);
        let app = read(format!(
            "Exec=a {}\nActions={}b;\n[Desktop Action a]\nName=a\nExec=a {}\n[Desktop Action b]\nName=b\nExec=b",
            "x".repeat(9000),
            many("a;"),
            "x".repeat(9000)
        ));
        assert_eq!(app.unwrap().unwrap().actions.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        let actions: String = (0..1000).map(|i| format!("[Desktop Action {i}]\nName=a\nExec=a\n")).collect();
        let ids: String = (0..1000).map(|i| format!("{i};")).collect();
        let app = read(format!(
            "Exec=a\nActions={ids}\nMimeType={}\nKeywords={}\nIcon={}\n{actions}",
            many("x-scheme-handler/http;"),
            many("k;"),
            many("i")
        ))
        .unwrap()
        .unwrap();
        assert_eq!(
            (app.actions.len(), app.types.len(), app.keywords.len(), app.icon.len()),
            (MAX_ACTIONS, MAX_TYPES, MAX_KEYWORDS, 10_000)
        );
        assert!(read(format!("Exec=a {}", many("x"))).unwrap_err().contains("too long"));
    }

    #[test]
    fn languages() {
        assert_eq!(variants("sr_RS.UTF-8@latin"), ["sr_RS@latin", "sr_RS", "sr@latin", "sr"]);
        assert_eq!(variants("de"), ["de"]);
        assert!(variants("").is_empty() && variants("@x").is_empty());
    }
}
