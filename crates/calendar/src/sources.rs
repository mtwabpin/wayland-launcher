//! Which calendars there are: files and folders, which are in the settings, and addresses from `agenda add`. An address often has a key in it, and
//! whoever has the address reads the calendar. So only its host is ever shown, and the rest is in the keyring if there is one.
use crate::web;
use launcher_core::{Secret, Secrets, complain, lock, paths};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use url::Url;

/// Whose secrets these are in the keyring.
pub const OWNER: &str = "agenda";
pub const MOST: usize = 50;

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// A file, or a folder with files.
    Disk(PathBuf),
    /// The host.
    Web(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub id: String,
    pub place: Place,
    /// In the settings, where the user may have written an address too.
    pub settings: bool,
    /// The address is in our file, because there was no keyring.
    pub open: bool,
}

impl Source {
    pub fn disk(path: PathBuf) -> Source {
        Source {
            id: format!("s-{:016x}", crate::ics::hash(&path.to_string_lossy())),
            place: Place::Disk(path),
            settings: true,
            open: false,
        }
    }
    pub fn host(&self) -> Option<&str> {
        if let Place::Web(host) = &self.place { Some(host) } else { None }
    }
    /// For the user, without anything secret.
    pub fn shown(&self) -> String {
        match &self.place {
            Place::Disk(path) => launcher_core::entry::clean(&paths::short(path)),
            Place::Web(host) => host.clone(),
        }
    }
}

/// What the user gives us, understood.
pub enum Given {
    Disk(PathBuf),
    Web(Url),
}

/// No error says what was typed: it may be an address with a mistake in it.
pub fn given(text: &str) -> Result<Given, String> {
    let text = text.trim();
    let text = ['"', '\''].iter().find_map(|q| text.strip_prefix(*q)?.strip_suffix(*q)).unwrap_or(text).trim();
    let small = text.get(..10.min(text.len())).unwrap_or_default().to_ascii_lowercase();
    if text.starts_with(['/', '~']) && text.contains("://") {
        return Err("give a path or an address, not both at once".into()); // The path is shown.
    }
    if text.starts_with('/') {
        return Ok(Given::Disk(text.into()));
    }
    if let Some(rest) = text.strip_prefix("~/") {
        let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).ok_or("there is no home folder")?;
        return Ok(Given::Disk(Path::new(&home).join(rest)));
    }
    if small.starts_with("file:") {
        let path = Url::parse(text).ok().and_then(|url| url.to_file_path().ok());
        return path.map(Given::Disk).ok_or("this address of a file can't be read".into());
    }
    if small.starts_with("http:") {
        return Err("only https addresses: over http, everybody on the way could read the calendar and its key".into());
    }
    let rest = ["webcal://", "webcals://", "https://"].iter().find(|s| small.starts_with(**s)).map(|s| &text[s.len()..]);
    let Some(rest) = rest else {
        return Err("write a whole path, such as ~/Calendars, or an address that begins with https:// or webcal://".into());
    };
    let url = Url::parse(&format!("https://{rest}")).map_err(|e| format!("this address can't be used: {e}"))?;
    // What could never be asked isn't kept.
    if !url.username().is_empty() || url.password().is_some() {
        return Err("an address with a name or password in it can't be used. Most services have a secret or public address for this".into());
    }
    if url.port().is_some() {
        return Err("an address with a port can't be used".into());
    }
    let name = url.domain().map(|d| d.trim_end_matches('.'));
    match name {
        Some(name) if !name.contains('.') || name.ends_with(".localhost") => {
            Err("this is no name of a website. Computers in your own network can't be reached".into())
        }
        Some(_) if url.as_str().len() <= 4000 => Ok(Given::Web(url)),
        Some(_) => Err("this address is too long".into()),
        None => Err("this address has a number in place of a name. Computers in your own network can't be reached".into()),
    }
}

/// As it is in the file: only what `agenda add` brought from the web. Files and folders are in the settings.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    id: String,
    host: String,
    /// Only without a keyring.
    #[serde(skip_serializing_if = "Option::is_none")]
    address: Option<String>,
}

pub struct Sources {
    /// Ours: sources.json, and what came from the web.
    pub folder: PathBuf,
    pub secrets: Arc<dyn Secrets>,
    /// Held by whoever changes a list, from reading it to writing it: two at once would lose one.
    pub edit: Mutex<()>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    settings: Vec<(Source, Option<Secret>)>,
    /// All that is in the settings, as the user wrote it, with the id of each file or folder. None: something else.
    texts: Vec<(String, Option<String>)>,
    /// Those of the settings that can't be used, and why.
    problems: Vec<String>,
    /// Addresses that the keyring gave us, so that it isn't asked each hour.
    known: BTreeMap<String, Secret>,
    /// Why the keyring gives us nothing now, and what it said when it asked the user last.
    closed: Option<String>,
    answer: Option<String>,
    /// The highest number that `add` has given to a calendar.
    last: u32,
}

impl Sources {
    pub fn new(folder: PathBuf, secrets: Arc<dyn Secrets>) -> Sources {
        Sources { folder, secrets, edit: Mutex::default(), state: Mutex::default() }
    }

    /// Reads nothing but the text in the settings. True when it is another one than before.
    pub fn configure(&self, all: &[String]) -> bool {
        let (mut settings, mut problems) = (Vec::<(Source, Option<Secret>)>::new(), vec![]);
        let mut texts = vec![];
        if all.len() > MOST {
            problems.push(format!("there are {} calendars in the settings, and only the first {MOST} are used", all.len()));
        }
        for (n, text) in all.iter().enumerate() {
            let given = given(text);
            let id = if let Ok(Given::Disk(path)) = &given { Some(Source::disk(path.clone()).id) } else { None };
            texts.push((text.clone(), id));
            if n >= MOST {
                continue;
            }
            let (new, address) = match given {
                Ok(Given::Disk(path)) => (Source::disk(path), None),
                Ok(Given::Web(url)) => {
                    let place = Place::Web(url.domain().unwrap_or_default().into());
                    let id = format!("s-{:016x}", crate::ics::hash(url.as_str()));
                    (Source { id, place, settings: true, open: false }, Some(Secret::new(url.into())))
                }
                Err(why) => {
                    problems.push(format!("Number {} in the list “sources” of the settings: {why}", n + 1));
                    continue;
                }
            };
            if !settings.iter().any(|s| s.0.id == new.id) {
                settings.push((new, address));
            }
        }
        let mut state = lock(&self.state);
        let ids = |all: &[(Source, Option<Secret>)]| all.iter().map(|s| s.0.id.clone()).collect::<Vec<_>>();
        let changed = ids(&settings) != ids(&state.settings);
        (state.settings, state.problems, state.texts) = (settings, problems, texts);
        changed
    }

    /// The list for the settings: what is there now, with `add` and without `remove`.
    pub fn list(&self, add: Option<&Path>, remove: Option<&Source>) -> Result<Vec<String>, String> {
        let state = lock(&self.state);
        // Whoever has written an address into config.toml has its key there. It must not get into one more file.
        if state.texts.iter().any(|t| t.1.is_none()) {
            let file = paths::short(&paths::config().join(launcher_core::settings::FILE));
            return Err(format!(
                "your list of calendars has more than files and folders in it. Change “sources” under [calendar] in {file}"
            ));
        }
        if add.is_some() && state.texts.len() >= MOST {
            return Err(format!("there are {MOST} calendars already"));
        }
        let old = state.texts.iter().filter(|t| remove.is_none_or(|r| t.1.as_ref() != Some(&r.id))).map(|t| Ok(t.0.clone()));
        // With "~/", because the home folder may have another name on the next computer.
        let text = |path: &Path| path.to_str().map(|_| paths::short(path)).ok_or("the name of this file isn't UTF-8 text".to_string());
        old.chain(add.map(text)).collect()
    }

    pub fn file(&self) -> PathBuf {
        self.folder.join("sources.json")
    }

    /// Whether there may be a calendar at all. Cheap, for a search.
    pub fn any(&self) -> bool {
        !lock(&self.state).settings.is_empty() || self.file().exists()
    }

    /// Ours. An error when there is a file that can't be read: then nobody must write a new one over it.
    fn ours(&self) -> Result<Vec<Saved>, String> {
        let name = || paths::short(&self.file());
        match std::fs::read(self.file()) {
            Ok(text) => serde_json::from_slice(&text).map_err(|e| format!("{} can't be read: line {}", name(), e.line())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(vec![]),
            Err(e) => Err(format!("{}: {e}", name())),
        }
    }

    fn prepare(&self, all: &[Saved]) -> Result<Prepared, String> {
        let text = serde_json::to_vec_pretty(all).map_err(|e| e.to_string())?;
        Prepared::new(&self.folder, "sources.json", &text)
    }

    /// All of them, and what is wrong with the lists.
    pub fn all(&self) -> (Vec<Source>, Vec<String>) {
        let state = lock(&self.state);
        let mut problems = state.problems.clone();
        let mut all: Vec<Source> = state.settings.iter().map(|s| s.0.clone()).collect();
        drop(state);
        let ours = self.ours().unwrap_or_else(|why| {
            problems.push(why);
            vec![]
        });
        all.extend(ours.into_iter().take(MOST).filter(|s| plain(&s.id)).map(|s| {
            let place = Place::Web(launcher_core::entry::clean(&s.host));
            Source { id: s.id, place, settings: false, open: s.address.is_some() }
        }));
        (all, problems)
    }

    /// The address of a calendar on the web. Never asks the keyring: `unlock` does, and what it finds is here afterwards.
    pub fn address(&self, source: &Source) -> Result<Secret, String> {
        let state = lock(&self.state);
        let known = state.settings.iter().find(|s| s.0.id == source.id).and_then(|s| s.1.clone());
        if let Some(address) = known.or_else(|| state.known.get(&source.id).cloned()) {
            return Ok(address);
        }
        let closed = state.closed.clone();
        drop(state);
        let saved = self.ours()?.into_iter().find(|s| s.id == source.id).and_then(|s| s.address);
        let gone = || "its address isn't in what is open of the keyring. Unlock the rest of it, or add the calendar again".into();
        saved.map(Secret::new).ok_or_else(|| closed.unwrap_or_else(gone))
    }

    /// Whether only the keyring knows its address.
    pub fn needs(&self, source: &Source) -> bool {
        !source.settings && !source.open && !lock(&self.state).known.contains_key(&source.id)
    }

    /// Whether the keyring gives us the addresses without a question to the user. This may take seconds, so what is to be shown at once uses
    /// `closed` instead.
    pub fn look(&self) -> bool {
        let locked = self.secrets.locked(OWNER);
        let mut state = lock(&self.state);
        state.closed = match locked {
            Ok(false) => None,
            // Whoever has asked the user knows more.
            Ok(true) => Some(state.answer.clone().unwrap_or("the keyring with its address is locked".into())),
            Err(why) => Some(why),
        };
        state.closed.is_none()
    }

    /// Why the keyring gave us nothing when somebody looked last.
    pub fn closed(&self) -> Option<String> {
        lock(&self.state).closed.clone()
    }

    /// Fetch all addresses, with one question to the user at most, and none if `look` says so.
    pub fn unlock(&self) -> Result<(), String> {
        let all = self.secrets.all(OWNER);
        let mut state = lock(&self.state);
        state.answer = all.as_ref().err().cloned();
        state.closed = state.answer.clone();
        state.known.extend(all?);
        Ok(())
    }

    /// Remember a calendar on the web, with its address in the keyring. Without a keyring it goes into our file, but only with `in_file`, when the
    /// user has read that and wants it. None: nothing is kept, and they have to be asked.
    pub fn add(&self, url: &Url, in_file: bool) -> Result<Option<Source>, String> {
        let _one = lock(&self.edit);
        let mut saved = self.ours()?;
        let (all, _) = self.all();
        if all.len() >= MOST {
            return Err(format!("there are {MOST} calendars already"));
        }
        let host = url.domain().unwrap_or_default().to_string();
        // Whether it is there already, if that takes no question. The keyring may keep a new one also when it can't say what it has.
        let same = |s: &&Source| s.host() == Some(host.as_str());
        if all.iter().filter(same).any(|s| self.needs(s)) && self.look() {
            let _ = self.unlock();
        }
        if all.iter().filter(same).any(|s| self.address(s).is_ok_and(|a| a.reveal() == url.as_str())) {
            return Err("this calendar is there already".into());
        }
        // Never one that was there before: a late answer for a calendar that is gone must not end in the new one.
        let used = saved.iter().filter_map(|s| s.id.strip_prefix('c')?.parse::<u32>().ok()).max().unwrap_or(0);
        let number = used.max(lock(&self.state).last).checked_add(1).ok_or("the list of calendars has a number in it that is too high")?;
        lock(&self.state).last = number;
        let id = format!("c{number}");
        let address = Secret::new(url.as_str().into());
        let open = match self.secrets.set(OWNER, &id, &address) {
            Ok(()) => None,
            // Only then. Whoever says no to the keyring doesn't want the address in a file instead.
            Err(why) if no_keyring(&why) && in_file => Some(url.as_str().to_string()),
            Err(why) if no_keyring(&why) => return Ok(None),
            Err(why) => return Err(why),
        };
        let source = Source { id: id.clone(), place: Place::Web(host.clone()), settings: false, open: open.is_some() };
        lock(&self.state).known.insert(id.clone(), address);
        // One of that name may have been taken away while it was just being asked for.
        web::forget(&self.folder, &id);
        saved.push(Saved { id: id.clone(), host, address: open });
        if let Err(why) = self.prepare(&saved).and_then(Prepared::put) {
            // Nobody would know any more whose address that is.
            if !source.open {
                let _ = self.secrets.remove(OWNER, &id);
            }
            lock(&self.state).known.remove(&id);
            return Err(why);
        }
        Ok(Some(source))
    }

    /// Forget one that `add` has brought.
    pub fn remove(&self, source: &Source) -> Result<(), String> {
        let _one = lock(&self.edit);
        let mut saved = self.ours()?;
        saved.retain(|s| s.id != source.id);
        // Before the address is gone: on a full disk all stays as it was.
        let new = self.prepare(&saved)?;
        if !source.open
            && let Err(why) = self.secrets.remove(OWNER, &source.id)
            && !no_keyring(&why)
        {
            return Err(format!("its address can't be taken out of the keyring: {why}")); // So all of it stays.
        }
        new.put()?;
        lock(&self.state).known.remove(&source.id);
        web::forget(&self.folder, &source.id);
        Ok(())
    }

    /// Copies whose address isn't in any list any more: the user has taken it out of the settings.
    pub fn sweep(&self) {
        let (all, problems) = self.all();
        let Ok(files) = std::fs::read_dir(&self.folder) else { return };
        if !problems.is_empty() {
            return; // Perhaps we just can't read the list.
        }
        for file in files.flatten() {
            let name = file.file_name();
            // “.new” is one that was being written when the launcher ended.
            let id =
                name.to_str().map(|n| n.strip_suffix(".new").unwrap_or(n)).and_then(|n| n.strip_suffix(".ics").or(n.strip_suffix(".json")));
            if id.is_some_and(|id| id != "sources" && !all.iter().any(|s| s.id == id)) {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }
}

/// Nobody keeps secrets on this computer. Everything else is a reason to stop: the keyring is locked, or the user has said no.
fn no_keyring(why: &str) -> bool {
    why.starts_with("there is no keyring")
}

/// An id becomes the name of a file.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() <= 30 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// A file that only the user can read, whole or not at all.
pub fn write(folder: &Path, name: &str, text: &[u8]) -> Result<(), String> {
    Prepared::new(folder, name, text)?.put()
}

/// The new version of a file, which lies beside the old one until `put`.
struct Prepared {
    new: PathBuf,
    file: PathBuf,
}

impl Prepared {
    fn new(folder: &Path, name: &str, text: &[u8]) -> Result<Prepared, String> {
        let prepared = Prepared { new: folder.join(format!("{name}.new")), file: folder.join(name) };
        let write = || {
            paths::private(folder)?;
            // One that is left from a crash may have other rights.
            let _ = std::fs::remove_file(&prepared.new);
            std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&prepared.new)?.write_all(text)
        };
        write().map_err(|e: std::io::Error| format!("{}: {e}", paths::short(&prepared.file)))?;
        Ok(prepared)
    }

    fn put(self) -> Result<(), String> {
        std::fs::rename(&self.new, &self.file).map_err(|e| format!("{}: {e}", paths::short(&self.file)))
    }
}

/// Nothing is left when it wasn't wanted after all.
impl Drop for Prepared {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.new);
    }
}

/// For what goes wrong where nobody waits for an answer.
pub fn told(result: Result<(), String>) {
    if let Err(why) = result {
        complain(why);
    }
}
