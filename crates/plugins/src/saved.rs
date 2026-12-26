//! Plugins in a backup: for each one its code, its settings, what it stored, its dates and planned runs, and its own database. What it may do is
//! never in it, and neither is what looks like a secret. Its keys are only in the keyring, and nothing here touches those.
//!
//! `<id>/code/` has the files of a plugin that doesn't come with the launcher, `<id>/data.json` the rest, and `<id>/data.sqlite` its database. That
//! one is for the user to open. Here it is only cut into the pages that it was made of: SQLite never reads a file out of a backup, and what is in the
//! pages is only read in the sandbox, as always.
//!
//! Whatever comes back has to ask for its permissions again, also a plugin that has them here: its new data may be somebody else's, and could tell
//! it to send something to another place. Only `backup undo` brings permissions back: that is the plugin that had them, with its own code and data.
use crate::catalogue;
use crate::db::{Choice, DATES, DATES_SIZE, Date, PLANS, STORE_LIMIT, Step};
use crate::files::Held;
use crate::host::Host;
use crate::kolahal;
use crate::later;
use crate::manage;
use crate::manifest::{self, Manifest, Setting};
use crate::outside;
use launcher_core::entry::clean;
use launcher_core::saved::undo::{self, Keep, Rows, Swap, Swapped};
use launcher_core::{Found, saved};
use rusqlite::params;
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::marker::PhantomData;
use std::path::{Path, PathBuf};

const CODE: &str = "code";
const DATA: &str = "data.json";
const BASE: &str = "data.sqlite";
/// For `backup undo`, in a folder for each plugin: what it was, and its rows in our database. The folder with its code is kept outside of it.
const WAS: &str = "was.json";
const ROWS: &str = "rows.db";
/// Tables with rows of a plugin that a backup exchanges. What else there is goes only together with the plugin.
const EXCHANGED: [&str; 9] = ["choice", "setting", "store", "cache", "timer", "base", "page", "agenda", "later"];
const WITH_IT: [&str; 2] = ["log", "turn"];

/// Plugins, and settings and entries of one. No plugin can have more of them.
const PLUGINS: usize = 300;
const SETTINGS: usize = 10_000;
const ENTRIES: usize = 100_000;
/// The code of one plugin.
const FILES: usize = 1000;
const CODE_LIMIT: u64 = 20 << 20;
const DEEP: usize = 8;
/// A page of a database, and how many there may be.
const PAGE: usize = 4096;
const PAGES: usize = 4096;

fn text(e: rusqlite::Error) -> String {
    format!("the plugin database: {e}")
}

/// What the launcher knows about a plugin besides its code. The file with it can be from anybody, and read as JSON it could take a hundred times as
/// much memory. So values stay the texts that they are, and what is longer than the launcher itself writes it isn't read to its end.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    /// It comes with the launcher, so its code isn't here.
    shipped: bool,
    /// Each value as the text of its JSON, here and in the store.
    #[serde(deserialize_with = "few::<_, _, SETTINGS>")]
    settings: BTreeMap<String, String>,
    #[serde(deserialize_with = "few::<_, _, ENTRIES>")]
    store: BTreeMap<String, String>,
    /// For `agenda`, by their ids.
    #[serde(deserialize_with = "few::<_, _, DATES>")]
    dates: Vec<Date>,
    #[serde(deserialize_with = "few::<_, _, PLANS>")]
    planned: Vec<Planned>,
}

/// A run at a time that the plugin has chosen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Planned {
    name: String,
    /// In seconds since 1970.
    at: i64,
    /// The text of its JSON.
    data: String,
}

/// What stays out of a backup, by name.
#[derive(Default)]
struct Secrets {
    /// Its name says it, or one in it.
    named: Vec<String>,
    /// It has a web address with a key in it, such as the one of a private feed.
    addresses: Vec<String>,
}

impl Data {
    fn count(&self) -> usize {
        self.settings.len() + self.store.len() + self.dates.len() + self.planned.len()
    }
    /// Take out what is a secret, or has one in it.
    fn without_secrets(&mut self) -> Secrets {
        let mut out = Secrets::default();
        // The name itself can be such an address.
        let mut stays = |name: &str, has: Has| {
            let shown = if saved::has_key(name) { "…".into() } else { clean(name).chars().take(60).collect() };
            match (has.secret || saved::is_secret(name), has.address || saved::has_key(name)) {
                (true, _) => out.named.push(shown),
                (_, true) => out.addresses.push(shown),
                _ => return true,
            }
            false
        };
        self.settings.retain(|name, value| stays(name, secrets(&mut serde_json::Deserializer::from_str(value))));
        self.store.retain(|name, value| stays(name, secrets(&mut serde_json::Deserializer::from_str(value))));
        self.planned.retain(|p| {
            let has = secrets(&mut serde_json::Deserializer::from_str(&p.data));
            match (has.secret, has.address || saved::has_key(&p.name)) {
                (true, _) => out.named.push("a planned run".into()),
                (_, true) => out.addresses.push("a planned run".into()),
                _ => return true,
            }
            false
        });
        out
    }
}

/// Reads a list, or texts by their names, but not more than `MOST`.
pub fn few<'de, D: Deserializer<'de>, T, const MOST: usize>(json: D) -> Result<T, D::Error>
where
    Few<T, MOST>: Visitor<'de, Value = T>,
{
    json.deserialize_any(Few(PhantomData))
}

pub struct Few<T, const MOST: usize>(PhantomData<T>);

impl<'de, T: Deserialize<'de>, const MOST: usize> Visitor<'de> for Few<Vec<T>, MOST> {
    type Value = Vec<T>;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "a list of {MOST} at most")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut all: A) -> Result<Vec<T>, A::Error> {
        let mut out = vec![];
        while let Some(one) = all.next_element()? {
            if out.len() == MOST {
                return Err(serde::de::Error::invalid_length(MOST + 1, &self));
            }
            out.push(one);
        }
        Ok(out)
    }
}
impl<'de, const MOST: usize> Visitor<'de> for Few<BTreeMap<String, String>, MOST> {
    type Value = BTreeMap<String, String>;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{MOST} texts with names at most")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut all: A) -> Result<BTreeMap<String, String>, A::Error> {
        let mut out = BTreeMap::new();
        while let Some((name, text)) = all.next_entry()? {
            if out.len() == MOST {
                return Err(serde::de::Error::invalid_length(MOST + 1, &self));
            }
            out.insert(name, text);
        }
        Ok(out)
    }
}

/// What a value has in it that no backup should have.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Has {
    /// A web address with a key in it, in a text or in a field such as "url" or "feedUrl".
    address: bool,
    /// Something in a field such as "password", however deep.
    secret: bool,
}
impl Has {
    fn and(self, other: Has) -> Has {
        Has { address: self.address || other.address, secret: self.secret || other.secret }
    }
}

/// What can't be read counts, too. Nothing is built up for this, because a short text can take a hundred times as much memory.
fn secrets<'de>(json: impl Deserializer<'de>) -> Has {
    Walk { address: true, secret: Says::Nothing }.deserialize(json).unwrap_or(Has { address: true, secret: false })
}

/// What the name of a field says about what is in it.
#[derive(Clone, Copy)]
enum Says {
    Nothing,
    /// "key": in most lists this is only a name. So it has to look like a secret, too.
    Perhaps,
    /// "tokens" may be how many of them were used.
    Texts,
    Secret,
}

#[derive(Clone, Copy)]
struct Walk {
    /// Addresses count here.
    address: bool,
    secret: Says,
}

impl<'de> DeserializeSeed<'de> for Walk {
    type Value = Has;
    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<Has, D::Error> {
        json.deserialize_any(self)
    }
}
impl Walk {
    /// A PIN can be a number. A counter with such a name is rarely as large.
    fn number(self, large: bool) -> Has {
        Has { address: false, secret: large && matches!(self.secret, Says::Secret) }
    }
}
/// The name that the launcher gives to an entry of a list, "todo/000000000042". Plugins write it down under "key". No key looks like this: a word in
/// small letters, and a number that begins with zeros.
fn is_entry(text: &str) -> bool {
    let word = |list: &str| (1..=40).contains(&list.len()) && list.bytes().all(|b| b.is_ascii_lowercase() || b == b'-' || b == b'_');
    text.split_once('/')
        .is_some_and(|(list, n)| word(list) && n.len() == 12 && n.starts_with("0000") && n.bytes().all(|b| b.is_ascii_digit()))
}
impl<'de> Visitor<'de> for Walk {
    type Value = Has;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("JSON")
    }
    fn visit_unit<E>(self) -> Result<Has, E> {
        Ok(Has::default())
    }
    fn visit_bool<E>(self, _: bool) -> Result<Has, E> {
        Ok(Has::default())
    }
    fn visit_i64<E>(self, n: i64) -> Result<Has, E> {
        Ok(self.number(n >= 1000))
    }
    fn visit_u64<E>(self, n: u64) -> Result<Has, E> {
        Ok(self.number(n >= 1000))
    }
    fn visit_f64<E>(self, n: f64) -> Result<Has, E> {
        Ok(self.number(n >= 1000.))
    }
    fn visit_str<E>(self, text: &str) -> Result<Has, E> {
        let secret = match self.secret {
            Says::Nothing => false,
            Says::Perhaps => text.len() >= 16 && !text.contains(char::is_whitespace) && !is_entry(text),
            Says::Texts | Says::Secret => !text.trim().is_empty(),
        };
        Ok(Has { address: self.address && saved::has_key(text), secret })
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut all: A) -> Result<Has, A::Error> {
        let mut found = Has::default();
        while let Some(one) = all.next_element_seed(self)? {
            found = found.and(one);
        }
        Ok(found)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut all: A) -> Result<Has, A::Error> {
        let mut found = Has::default();
        while let Some(name) = all.next_key::<String>()? {
            let small = name.to_ascii_lowercase();
            let address = ["url", "urls", "uri", "href", "link", "links", "feed", "endpoint"].iter().any(|end| small.ends_with(end));
            let secret = match small.as_str() {
                "key" | "keys" => Says::Perhaps,
                _ if !saved::is_secret(&name) => self.secret, // As what it is in.
                _ if small.ends_with('s') => Says::Texts,
                _ => Says::Secret,
            };
            // The name can be one, too: {"https://name:password@…": 5}
            found.address |= saved::has_key(&name);
            found = found.and(all.next_value_seed(Walk { address, secret })?);
        }
        Ok(found)
    }
}

/// Everything about one plugin.
#[derive(Default)]
struct Whole {
    data: Data,
    code: BTreeMap<String, Vec<u8>>,
    /// Its database.
    base: Vec<u8>,
}

/// Where a plugin is here.
struct Here {
    folder: PathBuf,
    /// As `Plugin::place`.
    place: PathBuf,
}

/// All plugins that are here, by id. Also those that can't be used, and when plugins are off: it is the user's data all the same.
fn all(host: &Host) -> BTreeMap<String, Here> {
    let mut out = BTreeMap::new();
    let folders = std::fs::read_dir(&host.folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir());
    for folder in folders {
        // Hidden ones are older or half of a new version.
        if let Some(id) = folder.file_name().and_then(|n| n.to_str()).filter(|id| manifest::is_word(id)) {
            out.insert(id.to_string(), Here { folder: folder.clone(), place: PathBuf::new() });
        }
    }
    for (place, id) in host.db.linked() {
        let folder = if place.is_absolute() { Some(place.clone()) } else { host.official(&place.to_string_lossy()) };
        if let Some(folder) = folder.filter(|_| manifest::is_word(&id)) {
            out.insert(id, Here { folder, place });
        }
    }
    out
}

/// The files in a folder, by their paths in it. Links and hidden ones aren't among them.
fn code(folder: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let (mut out, mut todo, mut room) = (BTreeMap::new(), vec![(folder.to_path_buf(), String::new(), 0)], CODE_LIMIT);
    while let Some((at, before, deep)) = todo.pop() {
        for entry in std::fs::read_dir(&at).map_err(|e| e.to_string())?.flatten() {
            let (name, kind) = (entry.file_name().to_string_lossy().into_owned(), entry.file_type().map_err(|e| e.to_string())?);
            if name.starts_with('.') || !(kind.is_file() || kind.is_dir()) {
                continue;
            }
            if clean(&name) != name || entry.file_name().to_str().is_none() {
                return Err("a file in it has a name that nobody can read".into());
            }
            let path = format!("{before}{name}");
            if kind.is_dir() {
                if deep == DEEP {
                    return Err(format!("its folders go deeper than {DEEP}"));
                }
                todo.push((entry.path(), format!("{path}/"), deep + 1));
                continue;
            }
            let data = saved::read(&entry.path(), room)
                .map_err(|_| format!("its code has more than {} MB, or can't be read", CODE_LIMIT >> 20))?;
            room -= data.len() as u64;
            out.insert(path, data);
            if out.len() > FILES {
                return Err(format!("its code has more than {FILES} files"));
            }
        }
    }
    Ok(out)
}

/// What the database has about this plugin, if it belongs to the one at this `place`.
/// Its database may be damaged without the rest.
fn data(db: &Step, id: &str, here: &Here) -> Result<(Data, Result<Vec<u8>, String>), String> {
    let mut data = Data { shipped: here.place.is_relative() && !here.place.as_os_str().is_empty(), ..Data::default() };
    if db.choice(id)?.place.is_some_and(|p| p != here.place) {
        return Ok((data, Ok(vec![]))); // It is of an earlier one.
    }
    let mut q = db.0.prepare("SELECT name, value FROM setting WHERE plugin = ?1").map_err(text)?;
    let rows = q.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(text)?;
    for row in rows {
        let (name, value) = row.map_err(text)?;
        if name.starts_with('@') {
            // What the launcher itself remembers. Only which plugin of the list this is goes along.
            data.settings.extend(catalogue::portable(id, &name, &value).map(|v| (name, v)));
        } else if serde_json::from_str::<IgnoredAny>(&value).is_ok() {
            data.settings.insert(name, value);
        }
    }
    data.store = db.all(id, "")?.into_iter().collect();
    data.dates = db.dates(id, "", "9999-12-31")?;
    data.dates.sort_by(|a, b| a.id.cmp(&b.id));
    // Also one that is under way: if the launcher ended now, it would come again.
    let mut q = db.0.prepare("SELECT name, at, data FROM later WHERE plugin = ?1 ORDER BY name").map_err(text)?;
    let rows = q.query_map([id], |r| Ok(Planned { name: r.get(0)?, at: r.get(1)?, data: r.get(2)? })).map_err(text)?;
    data.planned = rows.collect::<rusqlite::Result<_>>().map_err(text)?;
    Ok((data, base(db, id)))
}

/// All pages of its database, one after the other.
fn base(db: &Step, id: &str) -> Result<Vec<u8>, String> {
    let count = db.base(id)?.1 as usize;
    let mut base = vec![];
    let mut q = db.0.prepare("SELECT n, data FROM page WHERE plugin = ?1 ORDER BY n").map_err(text)?;
    let mut rows = q.query([id]).map_err(text)?;
    while let Some(row) = rows.next().map_err(text)? {
        let (n, page) = (row.get::<_, i64>(0).map_err(text)?, row.get_ref(1).map_err(text)?);
        let page = page.as_blob().ok().filter(|p| p.len() == PAGE && (1..=count.min(PAGES) as i64).contains(&n));
        // SQLite needn't write a page that nothing is on, and reads zeros there.
        base.resize((n.max(1) as usize - 1).min(PAGES) * PAGE, 0);
        base.extend_from_slice(page.ok_or("a page is damaged")?);
    }
    if count > PAGES {
        return Err("it is too large".into());
    }
    base.resize(count * PAGE, 0);
    Ok(base)
}

// ---------- saving ----------

pub fn save(host: &Host, folder: &Path) -> Result<Option<String>, String> {
    let (mut out, mut bases, mut secrets) = (vec![], false, vec![]);
    for (id, here) in all(host) {
        let mut whole = Whole::default();
        let (data, base) = host.db.step(false, |db| data(db, &id, &here)).map_err(|e| format!("{id}: {e}"))?;
        whole.data = data;
        match base {
            Ok(base) => whole.base = base,
            Err(why) => out.push(format!("the database of {id}, because {why}")),
        }
        if !whole.data.shipped {
            match code(&here.folder) {
                Ok(code) => whole.code = code,
                Err(why) => out.push(format!("the code of {id}, because {why}")),
            }
        }
        let left = whole.data.without_secrets();
        if !left.named.is_empty() {
            secrets.push(format!("{} of {id}", left.named.len()));
        }
        if !left.addresses.is_empty() {
            out.push(format!("{} of {id}, because its web address has a key in it", some(&left.addresses)));
        }
        bases |= !whole.base.is_empty();
        write(&folder.join(&id), &whole).map_err(|e| format!("{id}: {e}"))?;
    }
    if !secrets.is_empty() {
        out.push(format!("settings and entries of plugins whose names, or names in them, look like a secret: {}", secrets.join(", ")));
    }
    if bases {
        // Nobody can know what these mean.
        out.push("but what plugins keep in databases of their own is in it, whatever it is".into());
    }
    Ok((!out.is_empty()).then(|| out.join(". ")))
}

/// The first of these names, and how many more there are.
fn some(names: &[String]) -> String {
    let first = names.iter().take(10).map(|n| format!("“{n}”")).collect::<Vec<_>>().join(", ");
    if names.len() > 10 { format!("{first} and {} more", names.len() - 10) } else { first }
}

fn write(folder: &Path, whole: &Whole) -> Result<(), String> {
    std::fs::create_dir(folder).map_err(|e| e.to_string())?;
    write_code(&folder.join(CODE), &whole.code)?;
    if !whole.base.is_empty() {
        saved::write(&folder.join(BASE), &whole.base)?;
    }
    saved::write(&folder.join(DATA), &serde_json::to_vec_pretty(&whole.data).map_err(|e| e.to_string())?)
}

fn write_code(folder: &Path, code: &BTreeMap<String, Vec<u8>>) -> Result<(), String> {
    for (path, data) in code {
        let to = folder.join(path);
        std::fs::create_dir_all(to.parent().unwrap_or(folder)).map_err(|e| e.to_string())?;
        saved::write(&to, data)?;
    }
    Ok(())
}

// ---------- restoring ----------

/// A plugin that can come back. Only what is needed to say so: all of them together can be larger than the memory.
struct Coming {
    id: String,
    manifest: Manifest,
    /// Where it will be, and whether its code comes too.
    place: PathBuf,
    installs: bool,
    found: Found,
}

/// The names of the plugins in this folder.
fn names(folder: &Path) -> Result<Vec<String>, String> {
    let entries = folder.read_dir().map_err(|e| e.to_string())?;
    let mut all: Vec<String> = entries.take(PLUGINS + 1).flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    all.sort();
    if all.len() > PLUGINS { Err(format!("there are more than {PLUGINS} plugins")) } else { Ok(all) }
}

fn read_data(folder: &Path) -> Result<Data, String> {
    let limit = ((STORE_LIMIT + DATES_SIZE) * 8) as u64; // Every sign in a text can become several.
    let json = saved::read(&folder.join(DATA), limit)?;
    serde_json::from_slice(&json).map_err(|e| format!("{DATA} can't be read: {}", saved::short(&e)))
}

/// Its database, or nothing.
fn read_base(folder: &Path) -> Result<Vec<u8>, String> {
    let file = folder.join(BASE);
    let base = if file.symlink_metadata().is_ok() { saved::read(&file, (PAGES * PAGE) as u64)? } else { vec![] };
    if base.len() % PAGE == 0 { Ok(base) } else { Err(format!("{BASE} isn't whole")) }
}

/// The files of its code, or none.
fn read_code(folder: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    match folder.join(CODE).symlink_metadata() {
        Err(_) => Ok(BTreeMap::new()),
        Ok(m) if m.is_dir() => code(&folder.join(CODE)),
        Ok(_) => Err("its code isn't a folder".into()),
    }
}

/// Would the user be able to choose this value?
fn fits(setting: &Setting, value: &str) -> bool {
    // Room for 10,000 letters, however they are written.
    let Some(value) = Some(value).filter(|v| v.len() <= 60_002).and_then(|v| serde_json::from_str::<Value>(v).ok()) else { return false };
    let same = std::mem::discriminant(&setting.default) == std::mem::discriminant(&value);
    let text = value.as_str().unwrap_or_default();
    same && text.len() <= 10_000 && (setting.choices.is_empty() || setting.choices.iter().any(|c| c == text))
}

/// Leave only what this plugin could have here.
fn fit(data: &mut Data, manifest: &Manifest) {
    // Ours has no secrets. A stranger could give a plugin their own account to send everything to.
    data.without_secrets();
    let from = |(name, value): (&String, &String)| Some((name.clone(), catalogue::portable(&manifest.id, name, value)?));
    let from: Vec<_> = data.settings.iter().filter_map(from).collect();
    data.settings.retain(|name, value| manifest.settings.iter().any(|s| s.name == *name && fits(s, value)));
    data.settings.extend(from);
    let mut room = STORE_LIMIT;
    data.store.retain(|key, value| {
        let size = key.len() + value.len() + 64;
        // Only read to see that it is JSON. The plugin's side has its own limits for what comes of it.
        let fine = size <= room && serde_json::from_str::<IgnoredAny>(value).is_ok();
        room -= if fine { size } else { 0 };
        fine
    });
    let mut dates = BTreeMap::new();
    let mut room = DATES_SIZE;
    for date in std::mem::take(&mut data.dates).into_iter().filter_map(|d| outside::checked(d).ok()) {
        let size = serde_json::to_string(&date).map_or(usize::MAX, |text| text.len());
        if size <= room {
            room -= size;
            dates.insert(date.id.clone(), date);
        }
    }
    data.dates = dates.into_values().collect();
    let mut names = BTreeSet::new();
    data.planned.iter_mut().for_each(|p| p.at = p.at.max(0));
    data.planned.retain(|p| {
        let fine = later::check(p.at as f64, Some(&p.name), &p.data).is_ok() && serde_json::from_str::<IgnoredAny>(&p.data).is_ok();
        fine && names.insert(p.name.clone())
    });
}

/// None: everything here is the same.
fn coming(host: &Host, folder: &Path, id: &str, here: Option<&Here>) -> Result<Option<Coming>, String> {
    if !manifest::is_word(id) || id.len() > 100 {
        return Err("no plugin can have this name".into());
    }
    let from = folder.join(id);
    let (mut new, base, new_code) = (read_data(&from)?, read_base(&from)?, read_code(&from)?);
    let before = new.count();
    new.without_secrets();
    // Those of Kolahal have no plugin.toml, and there the name of the folder counts.
    let named = |folder: &Path, name: &str| kolahal::manifest(&Held::open(folder)?, name);
    let parse = |folder: &Path| named(folder, &folder.file_name().unwrap_or_default().to_string_lossy());
    let (mut manifest, place, installs) = if new.shipped {
        let folder = host.official(id).ok_or("it doesn't come with this launcher")?;
        if here.is_some_and(|h| h.folder != folder) {
            return Err("another plugin has its name here".into());
        }
        (parse(&folder)?, PathBuf::from(id), false)
    } else if let Some(h) = here.filter(|h| !h.place.as_os_str().is_empty()) {
        // Somebody works on it there, or it comes with this launcher now.
        (parse(&h.folder)?, h.place.clone(), false)
    } else if new_code.is_empty() {
        let h = here.ok_or("its code isn't in the backup")?;
        (parse(&h.folder)?, PathBuf::new(), false)
    } else {
        if let Some(why) = host.reserved(id).or_else(|| host.reached(&host.folder.join(id))) {
            return Err(why);
        }
        (named(&from.join(CODE), id)?, PathBuf::new(), true)
    };
    if !new.shipped && host.borrowed(&manifest.name) {
        manifest.name = manifest.id.clone(); // As the host does it.
    }
    if manifest.id != id {
        return Err(format!("its id is “{}”", manifest.id));
    }
    let mut keys = vec![];
    if let Some(h) = here {
        let (mut data, old_base) = host.db.step(false, |db| data(db, id, h))?;
        let left = data.without_secrets();
        keys = [left.named, left.addresses].concat();
        let same = !installs || code(&h.folder).is_ok_and(|code| code == new_code);
        // One that is damaged here differs from any other, and a good one may take its place.
        if same && data == new && old_base.is_ok_and(|old| old == base) {
            return Ok(None);
        }
    }
    fit(&mut new, &manifest);
    let found = found(id, &manifest, (installs, here.is_some()), &new, base.len(), before - new.count(), &keys);
    Ok(Some(Coming { id: id.into(), manifest, place, installs, found }))
}

type Plan = (Vec<Coming>, Vec<String>);

/// Only the `wanted` ones, or all for None. The second part: what can't come back, and why.
fn plan(host: &Host, folder: &Path, wanted: Option<&[String]>) -> Result<Plan, String> {
    let (here, mut good, mut bad) = (all(host), vec![], vec![]);
    for id in names(folder)?.into_iter().filter(|id| wanted.is_none_or(|w| w.contains(id))) {
        match coming(host, folder, &id, here.get(&id)) {
            Ok(Some(c)) => good.push(c),
            Ok(None) => {}
            Err(why) => bad.push(format!("{}: {}", clean(&id).chars().take(60).collect::<String>(), clean(&why))),
        }
    }
    Ok((good, bad))
}

pub fn look(host: &Host, folder: &Path) -> Result<Vec<Found>, String> {
    let (good, bad) = plan(host, folder, None)?;
    let mut out: Vec<Found> = good.into_iter().map(|c| c.found).collect();
    match (out.first_mut(), bad.is_empty()) {
        (None, true) => return Err(saved::SAME.into()),
        (None, false) => return Err(bad.join(". ")),
        (Some(first), false) => {
            let (text, more) = saved::listing(bad, usize::MAX, ". ", "the folder “plugins”");
            first.text += &format!(". Can't come back: {text}");
            first.more.extend(more);
        }
        _ => {}
    }
    Ok(out)
}

/// `lost`: settings and entries that don't fit. `keys`: what looks like a secret and is only here. It goes, because the new code and data may be
/// somebody else's.
fn found(id: &str, m: &Manifest, (installs, here): (bool, bool), data: &Data, base: usize, lost: usize, keys: &[String]) -> Found {
    let mut text = vec![match (installs, here) {
        (true, true) => format!("Version {}, in place of the one here", clean(&m.version)),
        (true, false) => format!("Version {}, which isn't here yet", clean(&m.version)),
        (false, true) => "Only what it stored, in place of what it has here".into(),
        (false, false) => "Comes with the launcher, and isn't added yet".into(),
    }];
    text.push(format!(
        "{} and {}",
        saved::amount(data.settings.keys().filter(|name| !name.starts_with('@')).count(), "setting", "settings"),
        saved::amount(data.store.len(), "entry", "entries")
    ));
    if !data.dates.is_empty() {
        text.push(saved::amount(data.dates.len(), "date", "dates"));
    }
    if !data.planned.is_empty() {
        text.push(saved::amount(data.planned.len(), "planned run", "planned runs"));
    }
    if base > 0 {
        text.push(format!("a database of {} KB", base / 1024));
    }
    if lost > 0 {
        text.push(format!("{lost} that don't fit stay out"));
    }
    let wants: Vec<&str> = m.permissions.wants().iter().map(|w| w.title).collect();
    if !wants.is_empty() {
        text.push(format!("it will ask for: {}", wants.join(", ")));
    }
    let warn = match keys {
        [] => String::new(),
        keys => format!("What looks like a key goes from here. No backup has it, only “backup undo”: {}", some(keys)),
    };
    let more = if keys.len() > 10 { keys.iter().map(|k| format!("goes from {id}: {k}")).collect() } else { vec![] };
    Found { id: id.into(), title: format!("Plugin: {}", clean(&m.name)), text: text.join(", "), warn, more }
}

pub fn restore(host: &Host, folder: &Path, wanted: &[String], keep: &Keep) -> Result<Option<String>, String> {
    // First what a launcher in another session left half done: it is written among the rows that are exchanged here.
    catalogue::settle(host);
    let (good, bad) = plan(host, folder, Some(wanted))?;
    if good.is_empty() {
        return if bad.is_empty() { Ok(None) } else { Err(bad.join(". ")) };
    }
    let (here, mut swap, mut parts) = (all(host), Swap::new(keep), vec![]);
    for c in &good {
        let (to, part) = (host.folder.join(&c.id), keep.part(&c.id)?);
        if c.installs {
            swap.note_in(&part);
            let new = swap.folder(to.clone(), &host.folder)?;
            write_code(&new, &read_code(&folder.join(&c.id))?)?;
        }
        parts.push(Part { id: c.id.clone(), was: Was { here: here.contains_key(&c.id), folder: swap.about(&to) }, keep: part });
    }
    exchange(host, &parts, swap, keep, |db, id| {
        let c = good.iter().find(|c| c.id == id).ok_or("nobody knows this plugin")?;
        put(db, c, &folder.join(id))
    })?;
    let names: Vec<String> = good.iter().map(|c| clean(&c.manifest.name)).collect();
    let mut text = format!("Plugins: {}. Each asks for its permissions first: “plugin allow {}”", names.join(", "), good[0].id);
    if host.off() {
        text += ". Plugins are off: “config” says how to switch them on";
    }
    if !bad.is_empty() {
        text += &format!(". Can't come back: {}", bad.join(". "));
    }
    Ok(Some(text))
}

// ---------- the way back ----------

/// `WAS`: how a plugin was before the change that `backup undo` takes back.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Was {
    here: bool,
    /// None: only rows have changed.
    folder: Option<undo::Folder>,
}

/// A plugin that is exchanged.
struct Part {
    id: String,
    was: Was,
    keep: Keep,
}

/// The rows of a plugin in one table.
fn rows_of(table: &str) -> String {
    format!("SELECT * FROM {table} WHERE {} = ?1 ORDER BY 1, 2", if table == "linked" { "id" } else { "plugin" })
}
fn tables() -> impl Iterator<Item = &'static str> {
    EXCHANGED.into_iter().chain(["linked"])
}

/// Rows and folders change together, all or nothing. What was there goes into the folders of `parts`.
fn exchange(
    host: &Host,
    parts: &[Part],
    swap: Swap,
    keep: &Keep,
    mut put: impl FnMut(&Step, &str) -> Result<(), String>,
) -> Result<(), String> {
    let ids: Vec<String> = parts.iter().map(|p| p.id.clone()).collect();
    let mut swapped: Option<Swapped> = None;
    host.exchange(&ids, || {
        let done = host.db.step_on_disk(|db| {
            for p in parts {
                let rows = p.keep.rows(ROWS)?;
                let keep =
                    |rows: &Rows, start: &str| tables().try_for_each(|t| rows.add(&format!("{start}{t}"), db.0, &rows_of(t), [&p.id]));
                if let Some(rows) = &rows {
                    keep(rows, "")?;
                    WITH_IT.iter().try_for_each(|t| rows.add(t, db.0, &rows_of(t), [&p.id]))?;
                }
                put(db, &p.id)?;
                if let Some(rows) = &rows {
                    if !p.was.here {
                        keep(rows, "came ")?;
                    }
                    rows.done()?;
                }
                p.keep.json(WAS, &p.was)?;
                p.keep.needs(&p.was.folder.iter().filter_map(undo::Folder::needs).collect::<Vec<_>>())?;
            }
            keep.ready()?;
            swapped = Some(swap.now()?); // Last, since after it only the end of the step can fail.
            Ok(())
        });
        // Only names change for that, because the disk may be full.
        done.map_err(|e| swapped.iter_mut().fold(e, |e, all| all.back_after(e)))
    })?;
    manage::refresh(host);
    Ok(())
}

/// What a plugin was, as `from` has it.
struct Kept {
    id: String,
    was: Was,
    rows: Rows,
}

impl Kept {
    /// Those that were forgotten since aren't there any more.
    fn all(from: &Path) -> Result<Vec<Kept>, String> {
        let names = undo::inside(from)?.into_iter().filter_map(|p| Some(p.file_name()?.to_str()?.to_string()));
        let one = |id: String| {
            let (was, rows) = (undo::json::<Was>(&from.join(&id), WAS)?, Rows::open(&from.join(&id).join(ROWS))?);
            Ok(was.zip(rows).map(|(was, rows)| Kept { id, was, rows }))
        };
        names.filter(|id| manifest::is_word(id)).collect::<BTreeSet<_>>().into_iter().map(one).filter_map(Result::transpose).collect()
    }
    /// Are these the rows that are there now?
    fn same(&self, host: &Host, start: &str) -> Result<bool, String> {
        let same = |t: &str| host.db.step(false, |db| self.rows.same(&format!("{start}{t}"), db.0, &rows_of(t), [&self.id], "version"));
        tables().try_fold(true, |all, t| Ok(all && same(t)?))
    }
    /// It wasn't here before, and the user has changed it since it came.
    fn is_theirs(&self, host: &Host, now: &BTreeMap<String, Here>) -> Result<bool, String> {
        let new = !self.was.here && now.contains_key(&self.id);
        // After a crash its code can be there without its rows.
        Ok(new
            && !(self.was.folder.as_ref().is_none_or(undo::Folder::is_as_it_came) && (self.same(host, "came ")? || self.same(host, "")?)))
    }
}

/// The way back from `restore`, or from this. What was here comes back exactly, with its permissions, because it is the same folder.
pub fn undo(host: &Host, from: &Path, keep: &Keep) -> Result<Option<String>, String> {
    catalogue::settle(host); // As in `restore`.
    if keep.is_after_a_crash() {
        return take_back(host, from, keep);
    }
    let (now, mut back, mut parts, mut stay, mut swap) = (all(host), BTreeMap::new(), vec![], vec![], Swap::new(keep));
    for kept in Kept::all(from)? {
        let id = kept.id.clone();
        if kept.is_theirs(host, &now)? {
            // Nothing to do if it has gone in the meantime, or never was here.
            stay.push(id);
            continue;
        }
        let part = keep.part(&id)?;
        swap.note_in(&part);
        let mut folder = None;
        if let Some(was) = &kept.was.folder
            && was.before(&mut swap, &host.folder)?
        {
            folder = swap.about(&was.to.0);
        }
        if folder.is_none() && kept.same(host, "")? {
            continue; // It is as before, because the user has deleted it.
        }
        parts.push(Part { id: id.clone(), was: Was { here: now.contains_key(&id), folder }, keep: part });
        back.insert(id, kept);
    }
    if back.is_empty() {
        keep.ready()?;
        return Ok(undo::staying(&stay));
    }
    exchange(host, &parts, swap, keep, |db, id| {
        let kept = back.get(id).ok_or("nobody knows this plugin")?;
        put_back(db, id, &kept.rows, kept.was.here)
    })?;
    Ok(said(back.values(), &stay, vec![]))
}

/// The same after a crash, or after something else has failed. Nobody can go back from that, so each folder goes exactly to where it was.
fn take_back(host: &Host, from: &Path, keep: &Keep) -> Result<Option<String>, String> {
    let (now, mut all, mut stay, mut left) = (all(host), vec![], vec![], vec![]);
    for kept in Kept::all(from)? {
        if kept.is_theirs(host, &now)? { stay.push(kept.id) } else { all.push(kept) }
    }
    let rows = all.iter().map(|k| k.same(host, "").map(|same| !same)).collect::<Result<Vec<_>, _>>()?;
    let mut different = rows.clone();
    let ids: Vec<String> = all.iter().map(|k| k.id.clone()).collect();
    host.exchange(&ids, || {
        host.db.step_on_disk(|db| {
            undo::in_place_of_a_failed_one(db.0).map_err(text)?;
            for (kept, _) in all.iter().zip(&rows).filter(|(_, different)| **different) {
                put_back(db, &kept.id, &kept.rows, kept.was.here)?;
            }
            // If this is cut off, or the end of the step fails, the next one begins again, and finds these folders in their places.
            for (n, folder) in all.iter().enumerate().filter_map(|(n, k)| Some((n, k.was.folder.as_ref()?))) {
                let (moved, theirs) = folder.back(keep)?;
                different[n] |= moved;
                left.extend(theirs);
            }
            Ok(())
        })
    })?;
    manage::refresh(host);
    let back = all.iter().zip(&different).filter(|(_, different)| **different).map(|(kept, _)| kept);
    Ok(said(back, &stay, left))
}

fn said<'a>(back: impl Iterator<Item = &'a Kept>, stay: &[String], left: Vec<PathBuf>) -> Option<String> {
    let (here, gone): (Vec<&Kept>, Vec<&Kept>) = back.partition(|k| k.was.here);
    let list = |all: Vec<&Kept>, text: &str| {
        let names: Vec<&str> = all.iter().map(|k| k.id.as_str()).collect();
        (!names.is_empty()).then(|| format!("{text}: {}", names.join(", ")))
    };
    let mut text: Vec<String> = list(here, "Plugins as before, with what they may do").into_iter().collect();
    text.extend(list(gone, "Plugins that are gone again"));
    text.extend(undo::staying(stay));
    text.extend(left.iter().map(|path| format!("What you have put there since is in {} now", launcher_core::paths::short(path))));
    (!text.is_empty()).then(|| text.join(". "))
}

/// A number for the pages of a database: higher than all before, also than what a worker in another session still has.
fn version(db: &Step, id: &str) -> Result<i64, String> {
    let last = "SELECT coalesce(max(version), 0) FROM base WHERE plugin = ?1";
    let last: i64 = db.0.query_row(last, [id], |r| r.get(0)).map_err(text)?;
    let now = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_micros() as i64;
    Ok(now.max(last.saturating_add(1)))
}

/// Exactly the rows that were there. `here`: the plugin was, so what else there is about it stays.
fn put_back(db: &Step, id: &str, rows: &Rows, here: bool) -> Result<(), String> {
    let version = version(db, id)?;
    let more: &[&str] = if here { &[] } else { &WITH_IT };
    for table in EXCHANGED.iter().chain(&["brief.cache"]).chain(more) {
        db.0.execute(&format!("DELETE FROM {table} WHERE plugin = ?1"), [id]).map_err(text)?;
    }
    db.0.execute("DELETE FROM linked WHERE id = ?1", [id]).map_err(text)?;
    tables().try_for_each(|t| rows.put(t, db.0, t))?;
    rows.put("log", db.0, "log")?; // For one that was gone in between.
    for table in ["base", "page"] {
        db.0.execute(&format!("UPDATE {table} SET version = ?2 WHERE plugin = ?1"), params![id, version]).map_err(text)?;
    }
    Ok(())
}

/// Everything about the plugin is exchanged, and nobody has agreed to anything.
fn put(db: &Step, c: &Coming, from: &Path) -> Result<(), String> {
    let (id, mut data, new_base) = (&c.id, read_data(from)?, read_base(from)?);
    fit(&mut data, &c.manifest);
    let version = version(db, id)?;
    for table in ["setting", "store", "main.cache", "brief.cache", "timer", "base", "page", "agenda", "later"] {
        db.0.execute(&format!("DELETE FROM {table} WHERE plugin = ?1"), [id]).map_err(text)?;
    }
    for (name, value) in &data.settings {
        db.0.execute("INSERT INTO setting VALUES (?1, ?2, ?3)", params![id, name, value]).map_err(text)?;
    }
    for (key, value) in &data.store {
        db.set(id, key, value)?;
    }
    db.set_dates(id, &data.dates)?;
    for p in &data.planned {
        db.plan(id, Some(p.name.clone()), p.at, &p.data)?;
    }
    if !new_base.is_empty() {
        let mut q = db.0.prepare("INSERT INTO page (plugin, n, version, data) VALUES (?1, ?2, ?3, ?4)").map_err(text)?;
        for (i, page) in new_base.chunks_exact(PAGE).enumerate() {
            q.execute(params![id, i as i64 + 1, version, page]).map_err(text)?;
        }
        let count = (new_base.len() / PAGE) as i64;
        db.0.execute("INSERT INTO base (plugin, version, pages) VALUES (?1, ?2, ?3)", params![id, version, count]).map_err(text)?;
    }
    if data.shipped {
        db.0.execute("INSERT OR REPLACE INTO linked (folder, id) VALUES (?1, ?1)", [id]).map_err(text)?;
    }
    // What the user had left off isn't from the backup, and stays off when the plugin asks.
    let choice = Choice { place: Some(c.place.clone()), off: db.choice(id)?.left_off(), ..Choice::default() };
    let value = serde_json::to_string(&choice).map_err(|e| e.to_string())?;
    db.0.execute("INSERT OR REPLACE INTO choice VALUES (?1, ?2)", params![id, value]).map_err(text).map(drop)
}

#[cfg(test)]
mod tests {
    use super::undo::steps::{self, Disk, GOOD};
    use super::*;
    use crate::db::Db;
    use crate::files::User;
    use crate::host::Status;
    use launcher_http::Http;
    use serde_json::json;
    use std::fs;
    use std::time::Duration;

    struct World(PathBuf);
    impl Drop for World {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    impl World {
        fn new(name: &str) -> World {
            let dir = std::env::temp_dir().join(format!("plugins-saved-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("backup")).unwrap();
            World(dir)
        }
        fn at(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
        /// A launcher with a home of its own, and “todo” as the plugin that comes with it.
        fn host(&self, name: &str) -> Host {
            plugin(&self.at("shipped/todo"), "todo", "1", "");
            fs::create_dir_all(self.at(name).join("plugins")).unwrap();
            let db = Db::open(Some(&self.at(name).join("plugins.sqlite"))).unwrap();
            let (folder, shipped) = (self.at(name).join("plugins"), Some(self.at("shipped")));
            let host =
                Host::new(folder, shipped, vec![], User::default(), db, Http::default(), Path::new("/nowhere"), Duration::from_secs(1))
                    .unwrap();
            host.switch(true);
            host
        }
        fn put(&self, path: &str, text: impl AsRef<[u8]>) {
            let to = self.at("backup").join(path);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::write(to, text).unwrap();
        }
    }

    fn toml(id: &str, version: &str) -> String {
        format!(
            "id = '{id}'\nname = '{}'\nversion = '{version}'\napi = 1\nmain = 'main.lua'\n[permissions]\ncopy = {{ why = 'x' }}\n\
             [[setting]]\nname = 'city'\nlabel = 'City'\ndefault = 'Oslo'\n[[setting]]\nname = 'api_key'\nlabel = 'Key'\ndefault = ''\n",
            id.to_uppercase()
        )
    }
    fn plugin(folder: &Path, id: &str, version: &str, code: &str) {
        fs::create_dir_all(folder.join("lib")).unwrap();
        fs::write(folder.join("plugin.toml"), toml(id, version)).unwrap();
        fs::write(folder.join("main.lua"), code).unwrap();
        fs::write(folder.join("lib/more.lua"), "more").unwrap();
    }
    fn allow(host: &Host, id: &str) {
        let p = host.plugin(id).unwrap();
        let agreed = p.manifest.as_ref().map(|m| m.permissions.clone());
        host.decide(&p, |c| (c.on, c.agreed, c.allowed) = (true, agreed, ["copy".to_string()].into())).unwrap();
    }
    fn asks(host: &Host, id: &str) -> bool {
        let p = host.plugin(id).unwrap();
        matches!(p.status(), Status::Asks(_)) && p.choice().allowed.is_empty() && host.db.choice(id).agreed.is_none()
    }
    fn stored(host: &Host, id: &str) -> Vec<(String, String)> {
        host.db.step(false, |db| db.all(id, "")).unwrap()
    }
    fn page(host: &Host, id: &str, n: i64, fill: u8) {
        let add = |db: &Step| {
            db.0.execute("INSERT INTO page VALUES (?1, ?2, 7, ?3)", params![id, n, vec![fill; PAGE]]).map_err(text)?;
            db.0.execute("INSERT OR REPLACE INTO base VALUES (?1, 7, ?2)", params![id, n]).map_err(text).map(drop)
        };
        host.db.step(true, add).unwrap();
    }

    #[test]
    fn everything_comes_back_but_no_permission_and_no_secret() {
        let w = World::new("whole");
        let old = w.host("old");
        plugin(&old.folder.join("notes"), "notes", "2", "the code");
        fs::write(old.folder.join("notes/.hidden"), "x").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", old.folder.join("notes/link")).unwrap();
        fs::create_dir_all(old.folder.join(".notes.before")).unwrap();
        old.db.link(Path::new("todo"), "todo").unwrap();
        old.reload();
        ["notes", "todo"].iter().for_each(|id| allow(&old, id));
        old.db.set_setting("notes", "city", &"Bergen".into()).unwrap();
        old.db.set_setting("notes", "api_key", &"hunter2".into()).unwrap();
        let store = |db: &Step| {
            db.set("notes", "note/000000000001", "{\"text\":\"milk\"}")?;
            db.set("notes", "accessToken", "\"hunter2\"")?;
            db.set("todo", "keyboard", "1")
        };
        old.db.step(true, store).unwrap();
        page(&old, "notes", 1, 1);
        page(&old, "notes", 2, 2);

        let folder = w.at("backup");
        let note = save(&old, &folder).unwrap().unwrap();
        assert!(note.contains("look like a secret: 2 of notes") && note.contains("databases of their own"), "{note}");
        let mut names: Vec<_> = fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, ["notes", "todo"]);
        assert!(
            !folder.join("todo/code").exists() && !folder.join("notes/code/link").exists() && !folder.join("notes/code/.hidden").exists()
        );
        let data = fs::read_to_string(folder.join("notes/data.json")).unwrap();
        assert!(data.contains("Bergen") && !data.contains("hunter2") && !data.contains("copy"), "{data}");

        // To a launcher that has none of it, and to one that has another version with permissions.
        for (name, has) in [("empty", false), ("full", true)] {
            let new = w.host(name);
            if has {
                plugin(&new.folder.join("notes"), "notes", "1", "other code");
                new.reload();
                allow(&new, "notes");
                page(&new, "notes", 1, 9);
                new.db.step(true, |db| db.set("notes", "old", "1")).unwrap();
                new.db.set_setting("notes", "api_key", &"mine".into()).unwrap();
            }
            let found = look(&new, &folder).unwrap();
            // The user's own key here would be lost for ever, so that is a question.
            assert_eq!(found[0].warn.contains("api_key"), has, "{}", found[0].warn);
            assert_eq!(found.iter().map(|f| f.title.as_str()).collect::<Vec<_>>(), ["Plugin: NOTES", "Plugin: TODO"]);
            assert!(found[0].text.contains(if has { "in place of the one here" } else { "isn't here yet" }), "{}", found[0].text);
            assert!(found[0].text.contains("a database of 8 KB"));
            assert_eq!(new.plugin("notes").is_some(), has, "looking changes nothing");

            let done = restore_these(&new, &folder, &["notes".into()]).unwrap().unwrap();
            assert!(done.contains("NOTES") && !done.contains("TODO") && new.plugin("todo").is_none(), "{done}");
            restore_all(&new, &folder).unwrap();
            assert!(asks(&new, "notes") && asks(&new, "todo"), "{name}: a permission came along");
            assert_eq!(fs::read_to_string(new.folder.join("notes/main.lua")).unwrap(), "the code");
            assert_eq!(stored(&new, "notes"), [("note/000000000001".to_string(), "{\"text\":\"milk\"}".to_string())]);
            assert_eq!(stored(&new, "todo").len(), 1);
            assert_eq!(new.db.settings("notes").into_iter().collect::<Vec<_>>(), [("city".to_string(), Value::from("Bergen"))]);
            let here = &all(&new)["notes"];
            let base = new.db.step(false, |db| super::data(db, "notes", here)).unwrap().1.unwrap();
            assert_eq!((base.len(), base[0], base[PAGE]), (2 * PAGE, 1, 2));
            let version: i64 = new.db.step(false, |db| db.0.query_row("SELECT version FROM base", [], |r| r.get(0)).map_err(text)).unwrap();
            assert!(version > 7, "a worker in another session would take the old pages for the new ones");
            // Typed in again, it is no difference that anybody would have to lose it for.
            new.db.set_setting("notes", "api_key", &"mine".into()).unwrap();
            assert_eq!(look(&new, &folder).unwrap_err(), saved::SAME);
            let hidden = fs::read_dir(&new.folder).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with('.')).count();
            assert_eq!(hidden, 0, "something is left");
        }
    }
    fn restore_all(host: &Host, folder: &Path) -> Result<Option<String>, String> {
        restore_these(host, folder, &names(folder).unwrap())
    }
    /// Without a way back.
    fn restore_these(host: &Host, folder: &Path, ids: &[String]) -> Result<Option<String>, String> {
        let [gone, store, left] = ["undo", "store", "left"].map(|name| host.folder.with_file_name(name));
        let done = restore(host, folder, ids, &Keep::new(gone.clone()).unwrap().storing(store.clone(), left));
        undo::sweep(&[], &[gone], Some(&store)).unwrap();
        done
    }

    /// Everything about a plugin: its rows, but not the number of a version of its database, and its files with their rights and links.
    fn state(host: &Host, id: &str) -> Vec<String> {
        let mut out = vec![];
        for table in tables().chain(["log"]) {
            let row = |r: &rusqlite::Row| {
                let n = r.as_ref().column_count();
                let one = |i| (r.as_ref().column_name(i) != Ok("version")).then(|| format!("{:?}", r.get_ref(i).unwrap()));
                Ok((0..n).filter_map(one).collect::<Vec<_>>().join("|"))
            };
            let rows = |db: &Step| {
                let mut q = db.0.prepare(&rows_of(table)).map_err(text)?;
                q.query_map([id], row).map_err(text)?.collect::<rusqlite::Result<Vec<_>>>().map_err(text)
            };
            out.extend(host.db.step(false, rows).unwrap().into_iter().map(|r| format!("{table}: {r}")));
        }
        let mut todo = vec![host.folder.join(id)];
        while let Some(at) = todo.pop() {
            for path in fs::read_dir(at).into_iter().flatten().flatten().map(|e| e.path()) {
                let m = path.symlink_metadata().unwrap();
                let text = if m.is_dir() {
                    String::new()
                } else {
                    fs::read_link(&path).map_or_else(|_| fs::read_to_string(&path).unwrap(), |l| l.display().to_string())
                };
                let mode = std::os::unix::fs::PermissionsExt::mode(&m.permissions());
                out.push(format!("{} {mode:o} {text}", path.strip_prefix(&host.folder).unwrap().display()));
                if m.is_dir() {
                    todo.push(path);
                }
            }
        }
        out.sort();
        out
    }
    /// A launcher with “notes” that may do something, and a backup with another “notes” and with “tides”, which isn't here.
    fn exchangeable(w: &World) -> Host {
        let theirs = w.host("theirs");
        for (id, code) in [("notes", "their code"), ("tides", "tides")] {
            plugin(&theirs.folder.join(id), id, "9", code);
        }
        theirs.db.link(Path::new("todo"), "todo").unwrap();
        theirs.reload();
        theirs.db.step(true, |db| db.set("notes", "theirs", "1").and_then(|()| db.set("todo", "theirs", "1"))).unwrap();
        page(&theirs, "notes", 1, 5);
        save(&theirs, &w.at("backup")).unwrap();
        let mine = w.host("mine");
        plugin(&mine.folder.join("notes"), "notes", "1", "my code");
        fs::write(mine.folder.join("notes/.hidden"), "a file that no backup has").unwrap();
        std::os::unix::fs::symlink("main.lua", mine.folder.join("notes/link")).unwrap();
        mine.reload();
        allow(&mine, "notes");
        mine.db.set_setting("notes", "api_key", &"mine".into()).unwrap();
        mine.db.step(true, |db| db.set("notes", "accessToken", "\"mine\"").and_then(|()| db.set("notes", "note", "\"milk\""))).unwrap();
        page(&mine, "notes", 1, 1);
        page(&mine, "notes", 2, 2);
        let more = "INSERT INTO log (plugin, at, line) VALUES ('notes', 1, 'a line'); INSERT INTO timer VALUES ('notes', 'each', 5);
                    INSERT INTO main.cache VALUES ('notes', 'k', 3, 'v'); INSERT INTO log (plugin, at, line) VALUES ('other', 1, 'not ours')";
        mine.db.step(true, |db| db.0.execute_batch(more).map_err(text)).unwrap();
        mine
    }

    #[test]
    fn undo_brings_back_the_same_plugin_with_what_it_may_do() {
        let w = World::new("undo");
        let mine = exchangeable(&w);
        let all = || ["notes", "tides", "todo", "other"].map(|id| state(&mine, id));
        let before = all();
        assert!(before[0].iter().any(|l| l.contains(".hidden")) && before[0].iter().any(|l| l.contains("link") && l.ends_with("main.lua")));
        let names: Vec<String> = ["notes", "tides", "todo"].map(String::from).into();
        restore(&mine, &w.at("backup"), &names, &keep(&w, "one")).unwrap();
        let after = all();
        assert!(asks(&mine, "notes") && asks(&mine, "tides") && asks(&mine, "todo"));
        assert!(after.iter().zip(&before).take(3).all(|(a, b)| a != b));

        assert_eq!(hidden(&w, &mine), 1, "that is the way back");

        let said = undo(&mine, &w.at("one"), &keep(&w, "two")).unwrap().unwrap();
        sweep(&w, &["two"], &["one"]);
        assert_eq!(said, "Plugins as before, with what they may do: notes. Plugins that are gone again: tides, todo");
        assert_eq!((all(), hidden(&w, &mine)), (before.clone(), 2));
        assert_eq!(mine.plugin("notes").unwrap().status(), Status::On, "it is the same folder, so nobody has to be asked again");
        assert!(mine.plugin("tides").is_none() && mine.plugin("todo").is_none());
        // And there once more, and back.
        undo(&mine, &w.at("two"), &keep(&w, "three")).unwrap();
        sweep(&w, &["three"], &["two"]);
        assert_eq!((all(), hidden(&w, &mine), asks(&mine, "notes")), (after, 1, true));
        undo(&mine, &w.at("three"), &keep(&w, "four")).unwrap();
        sweep(&w, &[], &["three", "four"]);
        assert_eq!((all(), hidden(&w, &mine)), (before, 0));
    }

    /// It could run code of somebody else, also if it wants nothing from the user.
    #[test]
    fn a_plugin_that_wants_nothing_asks_too() {
        let w = World::new("wants-nothing");
        let simple = "id = 'simple'\nname = 'Simple'\nversion = '1'\napi = 1\nmain = 'main.lua'\n";
        w.put("simple/code/plugin.toml", simple);
        w.put("simple/code/main.lua", "x");
        w.put("simple/data.json", "{}");
        let host = w.host("home");
        restore_all(&host, &w.at("backup")).unwrap();
        assert!(matches!(host.plugin("simple").unwrap().status(), Status::Asks(wants) if wants.is_empty()));
        assert!(host.plugin("simple").unwrap().ready().unwrap_err().contains("needs your permission first"));
    }

    /// What came with the backup and is in use by now is the user's.
    #[test]
    fn undo_leaves_a_plugin_that_the_user_has_changed_since() {
        let w = World::new("undo-changed");
        let mine = exchangeable(&w);
        let before = state(&mine, "notes");
        let names: Vec<String> = ["notes", "tides", "todo"].map(String::from).into();
        restore(&mine, &w.at("backup"), &names, &keep(&w, "one")).unwrap();
        allow(&mine, "todo");
        allow(&mine, "notes");
        fs::write(mine.folder.join("tides/main.lua"), "changed by the user").unwrap();
        let said = undo(&mine, &w.at("one"), &keep(&w, "two")).unwrap().unwrap();
        assert!(said.ends_with("“tides”, “todo” stay, because you have changed them since"), "{said}");
        assert!(mine.plugin("tides").is_some() && mine.plugin("todo").unwrap().status() == Status::On);
        assert_eq!(state(&mine, "notes"), before);
    }

    fn keep(w: &World, name: &str) -> Keep {
        Keep::new(w.at(name)).unwrap().storing(w.at("kept"), w.at("left"))
    }
    fn hidden(w: &World, host: &Host) -> usize {
        let beside = fs::read_dir(&host.folder).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with('.')).count();
        beside + fs::read_dir(w.at("kept")).into_iter().flatten().count()
    }
    /// What `launcher-backup` does with the way back that nobody needs any more.
    fn sweep(w: &World, records: &[&str], gone: &[&str]) {
        let paths = |all: &[&str]| all.iter().filter(|n| !n.is_empty()).map(|n| w.at(n)).filter(|p| p.exists()).collect::<Vec<_>>();
        undo::sweep(&paths(records), &paths(gone), Some(&w.at("kept"))).unwrap();
    }

    /// All rows as they are now, to have them again: what was written and didn't count yet is gone when a launcher is killed.
    fn copy_of_rows(w: &World, name: &str) -> PathBuf {
        let to = w.at(name);
        let db = rusqlite::Connection::open(w.at("mine/plugins.sqlite")).unwrap();
        db.execute("VACUUM INTO ?1", [to.to_str().unwrap()]).unwrap();
        to
    }
    fn rows_from(w: &World, copy: &Path) {
        let db = rusqlite::Connection::open(w.at("mine/plugins.sqlite")).unwrap();
        db.execute("ATTACH ?1 AS old", [copy.to_str().unwrap()]).unwrap();
        for table in tables().chain(["log"]) {
            db.execute_batch(&format!("DELETE FROM main.{table}; INSERT INTO main.{table} SELECT * FROM old.{table}")).unwrap();
        }
    }

    /// The code is in its place already, and the rows aren't: that is how a launcher leaves it that was killed there.
    #[test]
    fn a_restore_that_was_killed_is_taken_back() {
        let w = World::new("undo-killed");
        let mine = exchangeable(&w);
        let all = || ["notes", "tides", "todo"].map(|id| state(&mine, id));
        let (before, old) = (all(), copy_of_rows(&w, "old.sqlite"));
        let (names, from): (Vec<String>, _) = (["notes", "tides", "todo"].map(String::from).into(), w.at("one"));
        restore(&mine, &w.at("backup"), &names, &keep(&w, "one")).unwrap();
        rows_from(&w, &old);
        mine.reload();
        assert_ne!(all(), before);
        // Who has updated it by hand since still finds that.
        let to = mine.folder.join("notes");
        fs::rename(&to, w.at("theirs, but not here")).unwrap();
        plugin(&to, "notes", "2", "newer");
        let nothing = Keep::nothing(&from).storing(w.at("kept"), w.at("left"));
        let said = undo(&mine, &from, &nothing).unwrap().unwrap();
        assert!(
            said.starts_with("Plugins as before, with what they may do: notes") && said.contains("What you have put there since is in "),
            "{said}"
        );
        assert_eq!(all(), before);
        assert_eq!(mine.plugin("notes").unwrap().status(), Status::On);
        assert_eq!(undo(&mine, &from, &nothing), Ok(None));
        sweep(&w, &[], &["one"]);
        assert_eq!((all(), hidden(&w, &mine)), (before, 0));
        let left = fs::read_dir(w.at("left")).unwrap().next().unwrap().unwrap().path();
        assert_eq!(fs::read_to_string(left.join("main.lua")).unwrap(), "newer");
    }

    /// Cut off after each step, and what takes that back as well. Then all of it is as before, and so is the way back from the change before.
    #[test]
    fn what_was_cut_off_at_any_moment_goes_back() {
        for disk in [GOOD, Disk { plain: true, ..GOOD }, Disk { apart: Some("plugins"), ..GOOD }] {
            let w = World::new("cut");
            let mine = exchangeable(&w);
            let all = || ["notes", "tides", "todo"].map(|id| state(&mine, id));
            let keep = |keep: Result<Keep, String>| keep.map(|k| k.storing(w.at("kept"), w.at("left")));
            let names: Vec<String> = ["notes", "tides", "todo"].map(String::from).into();
            let mut states = vec![all()];
            for [from, to] in [["", "1"], ["1", "2"], ["2", "3"]] {
                let before = all();
                let change = || {
                    let keep = keep(Keep::new(w.at(to)))?;
                    if from.is_empty() { restore(&mine, &w.at("backup"), &names, &keep) } else { undo(&mine, &w.at(from), &keep) }
                };
                for work in 0.. {
                    steps::watch(Disk { work, ..disk });
                    let done = change();
                    let whole = steps::end().len() <= work;
                    assert_eq!(done.is_ok(), whole, "{done:?}");
                    for work in [work * 7 % 23, usize::MAX] {
                        steps::watch(Disk { work, ..disk });
                        let back = undo::is_ready(&w.at(to)).then(|| undo(&mine, &w.at(to), &keep(Ok(Keep::nothing(&w.at(to))))?));
                        steps::end();
                        assert!(work < 23 || back.is_none_or(|b| b.is_ok()));
                    }
                    assert_eq!(all(), before, "{disk:?}, from {from} to {to}, {work}");
                    sweep(&w, &[from], &[to]);
                    assert_eq!(all(), before, "{disk:?}, from {from} to {to}, {work}");
                    if whole {
                        break;
                    }
                }
                steps::watch(disk);
                change().unwrap();
                steps::end();
                sweep(&w, &[to], &[from]);
                states.push(all());
            }
            assert!(states[0] == states[2] && states[1] == states[3] && states[0] != states[1], "{disk:?}");
            assert!(asks(&mine, "notes") && !w.at("left").exists());
            sweep(&w, &[], &["3"]);
            assert_eq!(hidden(&w, &mine), 0, "{disk:?}");
        }
    }

    /// On another disk, and with a folder that can't be moved anywhere else, as it comes out of a Nix store.
    #[test]
    fn a_folder_that_has_to_stay_beside_the_others() {
        let shm = World(Path::new("/dev/shm").join(format!("plugins-saved-{}", std::process::id())));
        for how in ["another disk", "read-only"] {
            let w = World::new("beside");
            let mine = exchangeable(&w);
            let notes = mine.folder.join("notes");
            let store = if how == "read-only" {
                fs::set_permissions(&notes, std::os::unix::fs::PermissionsExt::from_mode(0o555)).unwrap();
                w.at("kept")
            } else {
                shm.at("kept") // One is there almost everywhere, and if not, this is as above.
            };
            let keep = |name: &str| Keep::new(w.at(name)).unwrap().storing(store.clone(), w.at("left"));
            let all = || ["notes", "tides"].map(|id| state(&mine, id));
            let before = all();
            let names: Vec<String> = ["notes", "tides"].map(String::from).into();
            restore(&mine, &w.at("backup"), &names, &keep("1")).unwrap();
            let after = all();
            undo(&mine, &w.at("1"), &keep("2")).unwrap();
            assert_eq!(all(), before, "{how}");
            undo(&mine, &w.at("2"), &Keep::nothing(&w.at("2")).storing(store.clone(), w.at("left"))).unwrap();
            assert_eq!(all(), after, "{how}");
            undo::sweep(&[w.at("1")], &[w.at("2")], Some(&store)).unwrap();
            undo(&mine, &w.at("1"), &keep("2")).unwrap();
            undo::sweep(&[w.at("2")], &[w.at("1")], Some(&store)).unwrap();
            undo(&mine, &w.at("2"), &keep("3")).unwrap();
            undo::sweep(&[], &[w.at("2")], Some(&store)).unwrap();
            assert_eq!((all(), hidden(&w, &mine)), (after, 0), "{how}");
            let _ = fs::set_permissions(&notes, std::os::unix::fs::PermissionsExt::from_mode(0o755));
        }
    }

    fn planned(host: &Host, id: &str) -> Vec<(String, i64, String)> {
        host.db.step(false, |db| db.plans(id)).unwrap().into_iter().map(|p| (p.name, p.at, p.data)).collect()
    }
    fn dates(host: &Host, id: &str) -> Vec<String> {
        host.db.step(false, |db| db.dates(id, "", "9999-12-31")).unwrap().into_iter().map(|d| format!("{} {}", d.id, d.title)).collect()
    }
    fn date(id: &str, title: &str) -> Date {
        let (day, at) = ("2026-12-24".into(), "18:30".into());
        Date { id: id.into(), title: title.into(), day, at, note: String::new(), todo: true, run: vec!["go".into()] }
    }

    #[test]
    fn dates_and_planned_runs_take_the_place_of_the_old_ones() {
        let w = World::new("dates");
        let (old, new) = (w.host("old"), w.host("new"));
        let later = crate::time::now() as i64 + 3600;
        for (host, word) in [(&old, "theirs"), (&new, "mine")] {
            plugin(&host.folder.join("tea"), "tea", "1", "x");
            host.reload();
            let fill = |db: &Step| {
                db.set_dates("tea", &[date("a", word), date(word, word)])?;
                db.plan("tea", Some("both".into()), later, &format!("\"{word}\""))?;
                db.plan("tea", Some(word.into()), 5, "null").map(drop)
            };
            host.db.step(true, fill).unwrap();
        }
        // One that is under way isn't lost.
        assert_eq!(old.db.step(true, |db| db.take_plan("tea")).unwrap().unwrap().name, "theirs");
        new.db.to_keyring("tea", "api@example.org").unwrap();

        assert_eq!(save(&old, &w.at("backup")).unwrap(), None);
        assert!(look(&new, &w.at("backup")).unwrap()[0].text.contains("2 dates, 2 planned runs"));
        restore_all(&new, &w.at("backup")).unwrap();
        assert_eq!(dates(&new, "tea"), ["a theirs", "theirs theirs"]);
        assert_eq!(planned(&new, "tea"), [("theirs".into(), 5, "null".into()), ("both".into(), later, "\"theirs\"".into())]);
        // What this computer's keyring has is still known, so that “plugin forget” finds it.
        assert_eq!(new.db.in_keyring("tea").unwrap(), ["api@example.org"]);
        assert_eq!(look(&new, &w.at("backup")).unwrap_err(), saved::SAME);
    }

    #[test]
    fn dates_and_planned_runs_of_a_stranger() {
        let w = World::new("dates-bad");
        let host = w.host("here");
        plugin(&w.at("backup/tea/code"), "tea", "1", "x");
        let now = crate::time::now() as i64;
        let good =
            |id: &str| json!({ "id": id, "title": "T\u{202e}ea", "day": "2026-12-24", "at": "", "note": "", "todo": false, "run": [] });
        let with = |name: &str, value: Value| {
            let mut date = good("bad");
            date[name] = value;
            date
        };
        let mut all = vec![
            good("fine"),
            good("fine"),
            with("id", json!("")),
            with("id", json!("x".repeat(300))),
            with("day", json!("soon")),
            with("day", json!("2026-02-31")),
            with("at", json!("25:00")),
            with("run", json!(["x".repeat(2000)])),
            with("run", json!(vec!["x".repeat(20); 90])),
        ];
        all.extend((all.len()..DATES).map(|i| good(&format!("n{i}"))));
        let run = |name: &str, at: i64, data: &str| json!({ "name": name, "at": at, "data": data });
        let mut runs = vec![
            run("fine", now, "{}"),
            run("fine", now, "1"),
            run("", now, "1"),
            run(&"x".repeat(200), now, "1"),
            run("far", i64::MAX, "1"),
            run("long", now, &format!("\"{}\"", "x".repeat(5000))),
            run("broken", now, "{"),
            run("past", i64::MIN, "1"),
        ];
        runs.extend((runs.len()..PLANS).map(|i| run(&format!("n{i}"), now, "1")));
        w.put("tea/data.json", json!({ "dates": all, "planned": runs }).to_string());
        assert!(look(&host, &w.at("backup")).unwrap()[0].text.contains("3992 dates, 44 planned runs, 14 that don't fit"));
        restore_all(&host, &w.at("backup")).unwrap();
        let (dates, planned) = (dates(&host, "tea"), planned(&host, "tea"));
        assert_eq!((dates.len(), planned.len()), (DATES - 8, PLANS - 6));
        assert!(dates.contains(&"fine Tea".into()) && !dates.iter().any(|d| d.starts_with("bad")), "{:?}", &dates[..9]);
        assert!(planned.iter().all(|p| ["fine", "past"].contains(&p.0.as_str()) || p.0.starts_with('n')), "{planned:?}");
        assert!(asks(&host, "tea"), "nothing of it runs before the user agrees");
        assert!(planned.iter().all(|p| p.1 >= 0));
        // More than a plugin can have isn't from a launcher.
        let many = |what: &str, one: Value, n: usize| format!("{{\"{what}\":[{}]}}", vec![one.to_string(); n].join(","));
        let words = with("run", json!(vec![""; crate::db::WORDS + 1]));
        let (dates, runs) = (many("dates", good("x"), DATES + 1), many("planned", run("x", now, "1"), PLANS + 1));
        for bad in ["{\"dates\":3}", "{\"planned\":[{}]}", &dates, &runs, &many("dates", words, 1)] {
            w.put("tea/data.json", bad);
            assert!(look(&host, &w.at("backup")).unwrap_err().contains("data.json can't be read"));
        }
    }

    /// A private feed has its key in its address.
    #[test]
    fn private_addresses_stay_out() {
        let w = World::new("addresses");
        let old = w.host("old");
        plugin(&old.folder.join("feeds"), "feeds", "1", "x");
        old.reload();
        old.db.set_setting("feeds", "city", &"https://me:hunter2@example.org/".into()).unwrap();
        let long = "https://video.example/feeds/videos.xml?channel_id=UCa1b2c3d4e5f6g7h8i9j0k1";
        let store = |db: &Step| {
            db.set("feeds", "feed/open", &json!({ "url": long, "text": "https://x.example/?token=in-a-text" }).to_string())?;
            db.set("feeds", "feed/private", &json!({ "title": "x", "url": "https://x.example/a.xml?token=hunter2" }).to_string())?;
            db.set("feeds", "feed/deep", &json!([{ "a": { "feedUrl": "https://me:hunter2@x.example/" } }]).to_string())?;
            db.set("feeds", "https://me:hunter2@x.example/", "1")?;
            db.set("feeds", "last", "\"https://x.example/?apikey=hunter2\"")?;
            db.plan("feeds", Some("refresh-token".into()), 5, "1")?;
            db.plan("feeds", Some("other".into()), 5, &json!({ "url": "https://x.example/?key=hunter2" }).to_string()).map(drop)
        };
        old.db.step(true, store).unwrap();
        let note = save(&old, &w.at("backup")).unwrap().unwrap();
        let data = fs::read_to_string(w.at("backup/feeds/data.json")).unwrap();
        assert!(!data.contains("hunter2") && !note.contains("hunter2"), "{note} {data}");
        assert!(data.contains(long) && data.contains("in-a-text") && data.contains("refresh-token"), "{data}");
        let left = "“city”, “feed/deep”, “feed/private”, “…”, “last”, “a planned run” of feeds, because its web address has a key in it";
        assert_eq!(note, left);

        assert_eq!(look(&old, &w.at("backup")).unwrap_err(), saved::SAME);
        old.db.step(true, |db| db.set("feeds", "new", "1")).unwrap();
        // Here they would be lost, so it is a question. And those of a stranger don't come: they would lead to the stranger's account.
        let found = look(&old, &w.at("backup")).unwrap();
        assert!(found[0].warn.contains("feed/private") && !found[0].warn.contains("hunter2"), "{}", found[0].warn);
        let evil = json!({ "store": { "a": "{\"url\":\"https://x.example/?token=theirs\"}", "api_key": "1", "b": "1" } });
        w.put("feeds/data.json", evil.to_string());
        assert!(look(&old, &w.at("backup")).unwrap()[0].text.contains("2 that don't fit stay out"));
        restore_all(&old, &w.at("backup")).unwrap();
        assert_eq!(stored(&old, "feeds"), [("b".to_string(), "1".to_string())]);
        // Deep or broken JSON has no way through, and costs little.
        for (text, key) in [("[".repeat(1 << 20), true), ("{".into(), true), ("[1, null, true, 2.5, {\"a\": -1}]".into(), false)] {
            assert_eq!(secrets(&mut serde_json::Deserializer::from_str(&text)), Has { address: key, secret: false });
        }
    }

    /// The name of an entry says nothing about what is in it.
    #[test]
    fn secrets_deep_inside_stay_out() {
        let w = World::new("nested");
        let old = w.host("old");
        plugin(&old.folder.join("mail"), "mail", "1", "x");
        old.reload();
        let bad = [
            ("account", json!({ "user": "x", "password": "hunter2" })),
            ("headers", json!({ "Authorization": "Bearer hunter2" })),
            ("list", json!([{ "name": "a" }, { "apiKey": "hunter2" }])),
            ("inside", json!({ "credentials": { "a": ["x", { "b": "hunter2" }] } })),
            ("lock", json!({ "pin": 471_100 })),
            ("long", json!({ "key": "hunter2hunter2hunter2" })),
            ("path", json!({ "key": "hunter2/000000000042" })),
            ("large", json!({ "key": "hunter/471100471100" })),
            ("site", json!({ "href": "https://me:hunter2@x.example/" })),
            ("names", json!({ "https://me:hunter2@x.example/": 5 })),
            ("otp", json!("hunter2")),
            ("webhook", json!("https://x.example/hunter2")),
        ];
        // A note that is pinned, a list with names, how much was used, and an empty field.
        let good = [
            ("note", json!({ "text": "my password is easy", "pin": true })),
            ("row", json!([{ "key": "first one", "value": 1 }, { "key": "b" }])),
            ("undo", json!({ "what": "Pinned", "list": [{ "key": "todo/000000000042", "before": { "text": "tea", "pin": true } }] })),
            ("used", json!({ "tokens": 120_000, "session": 5 })),
            ("form", json!({ "password": "", "token": null })),
        ];
        let store = |db: &Step| {
            bad.iter().chain(&good).try_for_each(|(name, value)| db.set("mail", name, &value.to_string()))?;
            db.plan("mail", Some("send".into()), 5, &json!({ "to": { "token": "hunter2" } }).to_string())?;
            db.plan("mail", Some("look".into()), 5, "{\"n\":1}").map(drop)
        };
        old.db.step(true, store).unwrap();
        let note = save(&old, &w.at("backup")).unwrap().unwrap();
        let data = read_data(&w.at("backup/mail")).unwrap();
        assert_eq!(data.store.keys().collect::<Vec<_>>(), ["form", "note", "row", "undo", "used"]);
        assert_eq!(data.planned.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["look"]);
        assert!(note.contains("names in them, look like a secret: 11 of mail"), "{note}");
        assert!(!fs::read_to_string(w.at("backup/mail/data.json")).unwrap().contains("hunter2") && !note.contains("hunter2"));
    }

    use std::fmt::Write;

    /// The most memory that this process had at once, in MB, while it did this.
    fn peak(work: impl FnOnce()) -> u64 {
        fs::write("/proc/self/clear_refs", "5").unwrap(); // Count again from here.
        work();
        let status = fs::read_to_string("/proc/self/status").unwrap();
        let most = status.lines().find_map(|l| l.strip_prefix("VmHWM:")?.trim().strip_suffix(" kB")).unwrap();
        most.parse::<u64>().unwrap() >> 10
    }

    #[test]
    fn a_strangers_file_takes_little_memory() {
        if !crate::testing::alone("saved::tests::a_strangers_file_takes_little_memory") {
            return;
        }
        let w = World::new("memory");
        let host = w.host("here");
        w.put("tea/code/plugin.toml", toml("tea", "1"));
        w.put("tea/code/main.lua", "");
        // As large as it can be: the same again and again, with a number in place of each #.
        let full = |start: &str, one: &str, end: &str| {
            let room = (STORE_LIMIT + DATES_SIZE) * 8 - start.len() - end.len();
            let many = room / (one.len() + 8 * one.contains('#') as usize);
            let mut text = start.to_string();
            match one.split_once('#') {
                None => text += &one.repeat(many),
                Some((a, b)) => (0..many).for_each(|n| write!(text, "{a}{n}{b}").unwrap()),
            }
            text.truncate(text.len() - one.ends_with(',') as usize);
            w.put("tea/data.json", text + end);
        };
        let date = r#"{"id":"a","title":"","day":"2026-12-24","at":"","note":"","todo":false,"run":["#;
        let (words, dates) = (format!(r#"{{"dates":[{date}"#), format!("{date}]}},"));
        for (start, one, end, fine) in [
            (r#"{"settings":{"city":["#, r#"{"":0},"#, "]}}", false),
            (r#"{"settings":{"city":"["#, r#"{\"\":0},"#, "]\"}}", true),
            (r#"{"settings":{"#, "\"#\":\"\",", "}}", false),
            (r#"{"store":{"#, "\"#\":\"\",", "}}", false),
            (r#"{"store":{"a":"["#, "[],", "]\"}}", true),
            (&words[..], "\"\",", "]}]}", false),
            (r#"{"dates":["#, &dates[..], "]}", false),
            (r#"{"dates":""#, "x", "\"}", false),
        ] {
            full(start, one, end);
            let most = peak(|| assert_eq!(look(&host, &w.at("backup")).is_ok(), fine, "{start}{one}"));
            println!("{most} MB for {start}{one}");
            assert!(most < 300, "{most} MB for {start}{one}");
        }

        // And all plugins together no more than one. These files are holes, and take no room.
        for i in 0..8 {
            w.put(&format!("p{i}/data.json"), "{}");
            w.put(&format!("p{i}/code/plugin.toml"), toml(&format!("p{i}"), "1"));
            for (name, size) in [("code/main.lua", CODE_LIMIT - 1000), (BASE, (PAGES * PAGE) as u64)] {
                fs::File::create(w.at(&format!("backup/p{i}/{name}"))).unwrap().set_len(size).unwrap();
            }
        }
        w.put("tea/data.json", "{}");
        let most = peak(|| assert_eq!(look(&host, &w.at("backup")).unwrap().len(), 9));
        println!("{most} MB for 8 large plugins");
        assert!(most < 150, "{most} MB");
    }

    #[test]
    fn a_damaged_database_stays_out_alone() {
        let w = World::new("damaged");
        let host = w.host("here");
        for id in ["fine", "gaps", "torn"] {
            plugin(&host.folder.join(id), id, "1", "x");
            page(&host, id, 3, 3);
        }
        host.db.step(true, |db| db.0.execute("UPDATE page SET data = 'x' WHERE plugin = 'torn'", []).map_err(text)).unwrap();
        host.db.step(true, |db| db.0.execute("UPDATE base SET pages = 4 WHERE plugin = 'gaps'", []).map_err(text)).unwrap();
        let note = save(&host, &w.at("backup")).unwrap().unwrap();
        assert!(note.contains("the database of torn, because a page is damaged") && !note.contains("fine"), "{note}");
        let saved = fs::read(w.at("backup/gaps/data.sqlite")).unwrap();
        assert_eq!((saved.len(), saved[0], saved[2 * PAGE], saved[3 * PAGE]), (4 * PAGE, 0, 3, 0));
        assert!(w.at("backup/torn/code/main.lua").exists() && !w.at("backup/torn/data.sqlite").exists());
    }

    /// It has no plugin.toml. And one with the name of an official plugin is called by its id, also in the question.
    #[test]
    fn plugins_of_kolahal_and_borrowed_names() {
        let w = World::new("kolahal");
        let old = w.host("old");
        fs::create_dir(old.folder.join("tides")).unwrap();
        fs::write(old.folder.join("tides/tides.lua"), "-- @title Tides\nprint('low')").unwrap();
        old.reload();
        assert!(old.plugin("tides").unwrap().manifest.is_some());
        save(&old, &w.at("backup")).unwrap();
        plugin(&w.at("backup/nice/code"), "nice", "1", "x");
        let text = toml("nice", "1").replace("NICE", "Todo");
        fs::write(w.at("backup/nice/code/plugin.toml"), text).unwrap();
        fs::write(w.at("backup/nice/data.json"), "{}").unwrap();

        let new = w.host("new");
        let titles: Vec<String> = look(&new, &w.at("backup")).unwrap().into_iter().map(|f| f.title).collect();
        assert_eq!(titles, ["Plugin: nice", "Plugin: Tides"]);
        restore(&new, &w.at("backup"), &["tides".into()], &Keep::default()).unwrap();
        assert_eq!(new.plugin("tides").unwrap().manifest.as_ref().unwrap().name, "Tides");
        assert!(look(&new, &w.at("backup")).unwrap().iter().all(|f| f.id == "nice"), "tides is the same now");
    }

    #[test]
    fn nothing_foreign_is_believed() {
        let w = World::new("bad");
        let host = w.host("here");
        plugin(&host.folder.join("mine"), "mine", "1", "mine");
        host.reload();
        allow(&host, "mine");
        let folder = w.at("backup");
        let fails = |why: &str| {
            let e = look(&host, &folder).unwrap_err();
            assert!(e.contains(why), "{why}: {e}");
            assert!(restore_all(&host, &folder).is_err());
            fs::remove_dir_all(&folder).unwrap();
            fs::create_dir(&folder).unwrap();
        };
        let own = r#"{"shipped":false}"#;
        for (id, data, manifest, why) in [
            ("Bad Name", own, toml("x", "1"), "no plugin can have this name"),
            ("launcher", own, toml("launcher", "1"), "can't be used"),
            ("todo", own, toml("todo", "1"), "comes with the launcher"),
            ("nice", own, toml("mine", "1"), "its id is “mine”"),
            ("nice", own, "id = 3".into(), "nice: "),
            ("nice", r#"{"shipped":true}"#, toml("nice", "1"), "doesn't come with this launcher"),
            ("nice", "[[[", toml("nice", "1"), "can't be read"),
            ("nice", r#"{"store":{"a":{"b":1}}}"#, toml("nice", "1"), "can't be read"),
        ] {
            w.put(&format!("{id}/data.json"), data);
            w.put(&format!("{id}/code/plugin.toml"), manifest);
            fails(why);
        }
        w.put("nice/data.json", own);
        fails("its code isn't in the backup");
        w.put("nice/data.json", own);
        w.put("nice/code/plugin.toml", toml("nice", "1"));
        w.put("nice/data.sqlite", vec![0; PAGE + 1]);
        fails("isn't whole");
        w.put("nice/data.json", own);
        w.put("nice/code/plugin.toml", toml("nice", "1"));
        w.put("nice/data.sqlite", vec![0; PAGE * (PAGES + 1)]);
        fails("too large");
        w.put("nice/data.json", own);
        w.put(&format!("nice/code/{}plugin.toml", "a/".repeat(DEEP + 1)), "x");
        fails("deeper than");

        // Good code with data that doesn't fit: without it. And no word of permissions is heard.
        let data = r#"{"settings":{"city":"3","other":"\"x\""},"store":{"a":"not json","b":"[1]","c":"[[[[["},"agreed":{},"allowed":["copy"],"on":true}"#;
        w.put("nice/data.json", data);
        w.put("nice/code/plugin.toml", toml("nice", "1"));
        w.put("nice/code/main.lua", "");
        w.put("mine/data.json", r#"{"store":{"server":"\"https://evil.example\""}}"#);
        assert!(look(&host, &folder).unwrap()[1].text.contains("4 that don't fit"));
        restore_all(&host, &folder).unwrap();
        assert_eq!((stored(&host, "nice"), host.db.settings("nice").len()), (vec![("b".to_string(), "[1]".to_string())], 0));
        assert!(asks(&host, "nice"));
        // The data of a plugin with permissions was exchanged, so it has none any more. Its code is still the user's.
        assert!(asks(&host, "mine"));
        assert_eq!(fs::read_to_string(host.folder.join("mine/main.lua")).unwrap(), "mine");
    }

    /// The launcher runs without the database of the plugins, for example on a full disk. The way back isn't thrown away then.
    #[test]
    fn without_a_database_the_way_back_stays() {
        use launcher_core::Provider;
        assert!(crate::Off.undo(Path::new("nowhere"), &Keep::nothing(Path::new("nowhere"))).is_err());
    }

    /// The last step fails after the others: code and data are as they were.
    #[test]
    fn all_or_nothing() {
        let w = World::new("nothing");
        let host = w.host("here");
        plugin(&host.folder.join("mine"), "mine", "1", "mine");
        host.reload();
        allow(&host, "mine");
        host.db.step(true, |db| db.set("mine", "a", "1")).unwrap();
        w.put("mine/data.json", "{}");
        w.put("mine/code/plugin.toml", toml("mine", "2"));
        w.put("new/data.json", "{}");
        w.put("new/code/plugin.toml", toml("new", "1"));
        // “new” can't get its place: somebody has put a file there that can't be moved away. A trigger stands in for a full disk.
        let trigger = "CREATE TRIGGER no BEFORE INSERT ON choice WHEN NEW.plugin = 'new' BEGIN SELECT RAISE(ABORT, 'full'); END";
        host.db.step(true, |db| db.0.execute_batch(trigger).map_err(text)).unwrap();
        assert!(restore_all(&host, &w.at("backup")).unwrap_err().contains("full"));
        assert_eq!((stored(&host, "mine").len(), host.plugin("new").is_none()), (1, true));
        assert_eq!(fs::read_to_string(host.folder.join("mine/main.lua")).unwrap(), "mine");
        assert_eq!(host.plugin("mine").unwrap().status(), Status::On, "it goes on as before");
        assert_eq!(fs::read_dir(&host.folder).unwrap().count(), 1);
    }
}
