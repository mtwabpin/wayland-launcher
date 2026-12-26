//! The list of plugins that can be had, and getting the files of one. The list comes with the launcher, made by `tools/catalogue`: it names
//! one commit of the repository, and each file with its size and checksum. Whatever changes there later doesn't match it and is refused.
use launcher_core::entry::clean;
use launcher_http::{Answer, Http, Request};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

const LIST: &str = include_str!("list.json");
/// GitHub's own address for one file of one commit.
const HOST: &str = "raw.githubusercontent.com";

/// Tests put a list here, for files from a web server of their own.
#[cfg(feature = "testing")]
pub static INSTEAD: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The longest file, as for the code of any plugin, and all files of one plugin together.
pub const FILE: usize = 1 << 20;
pub const TOTAL: usize = 4 << 20;
/// How many files a plugin may have.
pub const FILES: usize = 64;
/// How long getting one file may take, and all of them.
const ONE: Duration = Duration::from_secs(20);
const ALL: Duration = Duration::from_secs(60);

/// The files of a plugin by their path in its folder, with "/": "main.lua", "modules/rain.js".
pub type Files = BTreeMap<String, String>;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    /// "mtwabpin/kolahal-scripts", at GitHub.
    pub repository: String,
    /// The full number of the commit. GitHub finds the files by it, so they are always the same ones.
    pub commit: String,
    /// When it was made, in seconds since 1970. An older list never counts as an update.
    pub date: i64,
    pub licence: String,
    /// The text of the licence, which has to stay with every copy.
    pub notice: String,
    pub plugins: Vec<Entry>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// "tty-clock": its folder in the repository, and what the user types.
    pub name: String,
    pub title: String,
    pub about: String,
    pub author: String,
    pub version: String,
    pub tags: Vec<String>,
    pub here: Here,
    pub files: Vec<File>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct File {
    pub path: String,
    pub size: usize,
    /// In small letters.
    pub sha256: String,
}

/// How much of it works in this launcher. Somebody has tried that with exactly these files.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(try_from = "String")]
pub enum Here {
    Runs,
    /// "pictures on its page"
    Without(String),
    Untried,
    /// "it needs the calls of a phone"
    No(String),
}

impl TryFrom<String> for Here {
    type Error = String;
    fn try_from(text: String) -> Result<Here, String> {
        let text = clean(&text);
        match (text.as_str(), text.strip_prefix("without "), text.strip_prefix("no: ")) {
            ("", ..) => Ok(Here::Untried),
            ("runs", ..) => Ok(Here::Runs),
            (_, Some(what), _) => Ok(Here::Without(what.into())),
            (_, _, Some(why)) => Ok(Here::No(why.into())),
            _ => Err(format!("“{text}” doesn't say whether it runs here")),
        }
    }
}

impl std::fmt::Display for Here {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Here::Runs => write!(f, "runs"),
            Here::Without(what) => write!(f, "without {what}"),
            Here::Untried => write!(f, "not tried here yet"),
            Here::No(why) => write!(f, "not here: {why}"),
        }
    }
}

/// Small letters, digits, "-" and "_", as far as names of files go too. So a path has no "..", no hidden name, and means the same
/// everywhere.
fn is_part(part: &str) -> bool {
    let fine = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_';
    (1..=60).contains(&part.len()) && part.chars().all(fine)
}
/// "main.lua" or "modules/rain.js". Never plugin.toml or the licence: those two are the launcher's to write.
fn is_path(path: &str) -> bool {
    let (folder, file) = path.split_once('/').unwrap_or(("top", path));
    let kinds = ["lua", "js", "agsl", "html", "css", "svg"];
    is_part(folder) && file.split_once('.').is_some_and(|(stem, kind)| is_part(stem) && kinds.contains(&kind))
}
fn is_number(text: &str, digits: usize) -> bool {
    text.len() == digits && text.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

pub fn checksum(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

impl List {
    /// The one that came with the launcher. Read when somebody asks for it and not before.
    pub fn ours() -> Result<List, String> {
        #[cfg(feature = "testing")]
        if let Some(text) = &*INSTEAD.lock().unwrap() {
            return List::read(text);
        }
        List::read(LIST)
    }

    /// Everything in it is checked, although this one is ours: so nobody has to think of it on the day when it comes from somewhere else.
    pub fn read(text: &str) -> Result<List, String> {
        let bad = |why: String| format!("the list of plugins can't be used: {why}");
        if text.len() > TOTAL {
            return Err(bad("it is too large".into()));
        }
        let mut list: List = serde_json::from_str(text).map_err(|e| bad(e.to_string()))?;
        list.check().map_err(bad)?;
        Ok(list)
    }

    fn check(&mut self) -> Result<(), String> {
        let fine = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
        let name = |n: &str| !n.is_empty() && !n.starts_with('.') && n.chars().all(fine);
        if !self.repository.split_once('/').is_some_and(|(who, what)| name(who) && name(what)) {
            return Err(format!("“{}” isn't the name of a repository", clean(&self.repository)));
        }
        if !is_number(&self.commit, 40) {
            return Err("it names no commit".into());
        }
        self.licence = short(&self.licence, 60);
        let mut names = BTreeSet::new();
        for p in &mut self.plugins {
            if !is_part(&p.name) || !names.insert(p.name.clone()) {
                return Err(format!("“{}” can't be a name, or is there twice", clean(&p.name)));
            }
            p.check().map_err(|why| format!("{}: {why}", p.name))?;
        }
        Ok(())
    }

    pub fn find(&self, name: &str) -> Option<&Entry> {
        self.plugins.iter().find(|p| p.name == name)
    }

    /// Those that fit all words, and work best here first.
    pub fn search(&self, words: &[&str]) -> Vec<&Entry> {
        let words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
        let mut found: Vec<&Entry> = self.plugins.iter().filter(|p| words.iter().all(|w| p.words().contains(w))).collect();
        found.sort_by_key(|p| {
            let named = words.iter().any(|w| p.name.contains(w.as_str()));
            (matches!(p.here, Here::No(_)), !words.is_empty() && !named, rank(&p.here))
        });
        found
    }

    fn address(&self, entry: &Entry, file: &File) -> String {
        // Nothing in it needs to be escaped, see `check`.
        format!("https://{HOST}/{}/{}/scripts/{}/{}", self.repository, self.commit, entry.name, file.path)
    }

    /// Get all files of a plugin, into memory. Nobody sees one that isn't exactly what the list says.
    pub fn fetch(&self, http: &Http, entry: &Entry, stopped: impl Fn() -> bool) -> Result<Files, String> {
        let end = Instant::now() + ALL;
        let mut files = Files::new();
        for file in &entry.files {
            if stopped() {
                return Err("stopped".into());
            }
            let timeout = ONE.min(end.saturating_duration_since(Instant::now()));
            let url = self.address(entry, file);
            // Lookups of names are counted by who asks. No plugin can have this id.
            let ask = Request { plugin: crate::manage::COMMAND.into(), method: "GET".into(), url, timeout, ..Request::default() };
            let answer = answer(http, ask, &stopped)?;
            if answer.status != 200 {
                return Err(format!("{HOST} has no {} any more (it answered {})", file.path, answer.status));
            }
            if answer.body.len() != file.size || checksum(answer.body.as_bytes()) != file.sha256 {
                return Err(format!("{} isn't the file that was checked for this launcher: its checksum is another one", file.path));
            }
            files.insert(file.path.clone(), answer.body);
        }
        Ok(files)
    }
}

/// Somebody else waits for the server, so that "stop" is heard also while it says nothing. A question that nobody waits for any more ends by itself,
/// after its `timeout` at the latest.
fn answer(http: &Http, ask: Request, stopped: &impl Fn() -> bool) -> Result<Answer, String> {
    let (send, answer) = channel();
    let http = http.clone();
    let wait = move || _ = send.send(http.fetch(&[HOST.into()], &ask));
    std::thread::Builder::new().name("plugin get".into()).spawn(wait).map_err(|e| format!("There is no room for one more thread: {e}"))?;
    loop {
        match answer.recv_timeout(Duration::from_millis(100)) {
            Ok(answer) => return answer,
            Err(RecvTimeoutError::Timeout) if !stopped() => {}
            Err(RecvTimeoutError::Timeout) => return Err("stopped".into()),
            Err(RecvTimeoutError::Disconnected) => return Err(format!("{HOST} couldn't be asked")),
        }
    }
}

fn rank(here: &Here) -> u8 {
    match here {
        Here::Runs => 0,
        Here::Without(_) => 1,
        Here::Untried => 2,
        Here::No(_) => 3,
    }
}

fn short(text: &str, most: usize) -> String {
    clean(text).trim().chars().take(most).collect()
}

impl Entry {
    fn check(&mut self) -> Result<(), String> {
        for (text, most) in [(&mut self.title, 60), (&mut self.about, 400), (&mut self.author, 60)] {
            *text = short(text, most);
        }
        self.version = crate::manifest::version(&self.version);
        self.tags = self.tags.iter().take(30).map(|t| short(t, 40)).collect();
        if self.files.is_empty() || self.files.len() > FILES {
            return Err(format!("it needs 1 to {FILES} files"));
        }
        let mut paths = BTreeSet::new();
        for f in &self.files {
            if !is_path(&f.path) || !paths.insert(&f.path) {
                return Err(format!("“{}” can't be the name of a file, or is there twice", clean(&f.path)));
            }
            if !(1..=FILE).contains(&f.size) || !is_number(&f.sha256, 64) {
                return Err(format!("{} has a wrong size or no checksum", f.path));
            }
        }
        if self.size() > TOTAL {
            return Err("its files are too large".into());
        }
        Ok(())
    }
    pub fn size(&self) -> usize {
        self.files.iter().map(|f| f.size).sum()
    }
    /// Where the user searches.
    fn words(&self) -> String {
        [&self.name, &self.title, &self.about, &self.author, &self.tags.join(" "), &self.here.to_string()]
            .map(|t| t.to_lowercase())
            .join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(change: impl Fn(&mut serde_json::Value)) -> Result<List, String> {
        let file = serde_json::json!({ "path": "moon.lua", "size": 3, "sha256": checksum(b"abc") });
        let entry = serde_json::json!({
            "name": "moon", "title": "Moon", "about": "The moon today", "author": "Ann", "version": "1", "tags": ["sky"], "here": "runs",
            "files": [file],
        });
        let mut list = serde_json::json!({
            "repository": "ann/things", "commit": "a".repeat(40), "date": 5, "licence": "MIT", "notice": "x", "plugins": [entry],
        });
        change(&mut list);
        List::read(&list.to_string())
    }

    #[test]
    fn the_real_list() {
        let list = List::ours().unwrap();
        assert!(list.plugins.len() > 100 && list.notice.contains("Permission is hereby granted"));
        assert_eq!(list.search(&[]).len(), list.plugins.len());
        assert_eq!(list.search(&["Clock", "tty"]).first().unwrap().name, "tty-clock");
        assert!(list.search(&["no such thing"]).is_empty());
        assert!(
            list.plugins.iter().all(|p| p.files.iter().any(|f| f.path == format!("{}.lua", p.name) || f.path == format!("{}.js", p.name)))
        );
    }

    #[test]
    fn a_hostile_list() {
        list(|_| ()).unwrap();
        for path in [
            "../x.lua", "..", "/etc/x.js", "a/../x.lua", "a/b/c.lua", "a//x.js", ".x.lua", "x", "x.lua.js", "x.sh", "x.so", "plugin.toml",
            "LICENSE", "X.lua", "x.desktop", "a\\x.lua", "x\0.lua", "x.lua ", "ⅹ.lua", "", ".lua", "a/.lua", "%2e%2e/x.js", "x.lua?a",
            "x.lua#a",
        ] {
            assert!(list(|l| l["plugins"][0]["files"][0]["path"] = path.into()).is_err(), "{path:?}");
        }
        for name in ["../moon", "", "Moon", "a/b", "moon?", ".."] {
            assert!(list(|l| l["plugins"][0]["name"] = name.into()).is_err(), "{name:?}");
        }
        for repository in ["ann", "ann/things/more", "../things", "ann/..", "ann/a b", "ann/a?b", "/", "evil.example/@ann/things"] {
            assert!(list(|l| l["repository"] = repository.into()).is_err(), "{repository:?}");
        }
        for commit in ["main", "", "../main", &"A".repeat(40), &"a".repeat(41)] {
            assert!(list(|l| l["commit"] = (*commit).into()).is_err(), "{commit:?}");
        }
        for size in [0, FILE + 1] {
            assert!(list(|l| l["plugins"][0]["files"][0]["size"] = size.into()).is_err());
        }
        assert!(list(|l| l["plugins"][0]["files"][0]["sha256"] = "00".into()).is_err());
        assert!(list(|l| l["plugins"][0]["files"] = vec![0; 0].into()).is_err());
        assert!(list(|l| l["plugins"][0]["here"] = "perhaps".into()).is_err());
        assert!(list(|l| l["plugins"][0]["run"] = "x".into()).is_err());
        let twice = |l: &mut serde_json::Value, at: &str| {
            let all = l.pointer_mut(at).unwrap().as_array_mut().unwrap();
            all.push(all[0].clone());
        };
        assert!(list(|l| twice(l, "/plugins")).is_err() && list(|l| twice(l, "/plugins/0/files")).is_err());
        assert!(List::read(&" ".repeat(TOTAL + 1)).is_err() && List::read(&"[".repeat(100_000)).is_err() && List::read("").is_err());
        let shown = list(|l| l["plugins"][0]["about"] = "a\u{202e}b\n\x1b[31m".into()).unwrap();
        assert_eq!(shown.plugins[0].about, "ab[31m");
    }

    #[test]
    fn what_works_comes_first() {
        let list = list(|l| {
            let one = l["plugins"][0].clone();
            let with = |name: &str, here: &str| {
                let mut p = one.clone();
                (p["name"], p["here"]) = (name.into(), here.into());
                p
            };
            l["plugins"] = vec![with("a", "no: it needs a phone"), with("b", ""), with("c", "without pictures"), with("d", "runs")].into();
        });
        let list = list.unwrap();
        let names = |words: &[&str]| list.search(words).iter().map(|p| p.name.clone()).collect::<String>();
        assert_eq!((names(&[]), names(&["moon"]), names(&["runs"])), ("dcba".into(), "dcba".into(), "d".into()));
        assert_eq!(list.plugins[0].here.to_string(), "not here: it needs a phone");
    }
}
