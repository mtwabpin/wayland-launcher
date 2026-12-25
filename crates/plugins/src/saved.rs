//! Plugins in a backup: for each one its code, its settings, what it stored, its dates and planned runs, and its own database. What it may do is
//! never in it, and neither is what looks like a secret. Its keys are only in the keyring, and nothing here touches those.
//!
//! `<id>/code/` has the files of a plugin that doesn't come with the launcher, `<id>/data.json` the rest, and `<id>/data.sqlite` its database. That
//! one is for the user to open. Here it is only cut into the pages that it was made of: SQLite never reads a file out of a backup, and what is in the
//! pages is only read in the sandbox, as always.
//!
//! Whatever comes back has to ask for its permissions again, also a plugin that has them here: its new data may be somebody else's, and could tell
//! it to send something to another place.
use crate::db::{Choice, DATES, DATES_SIZE, Date, PLANS, STORE_LIMIT, Step};
use crate::files::Held;
use crate::host::Host;
use crate::kolahal;
use crate::later;
use crate::manage;
use crate::manifest::{self, Manifest, Setting};
use crate::outside;
use launcher_core::entry::clean;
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
    /// Its name says it.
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
        let mut stays = |name: &str, key: bool| {
            let shown = if saved::has_key(name) { "…".into() } else { clean(name).chars().take(60).collect() };
            match (saved::is_secret(name), key || saved::has_key(name)) {
                (true, _) => out.named.push(shown),
                (_, true) => out.addresses.push(shown),
                _ => return true,
            }
            false
        };
        self.settings.retain(|name, value| stays(name, has_key(&mut serde_json::Deserializer::from_str(value))));
        self.store.retain(|name, value| stays(name, has_key(&mut serde_json::Deserializer::from_str(value))));
        self.planned.retain(|p| {
            let key = saved::has_key(&p.name) || has_key(&mut serde_json::Deserializer::from_str(&p.data));
            if key {
                out.addresses.push("a planned run".into());
            }
            !key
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

/// Is there a web address with a key in it, in a text or in a field such as "url" or "feedUrl"? What can't be read counts, too. Nothing is built up
/// for this, because a short text can take a hundred times as much memory.
fn has_key<'de>(json: impl Deserializer<'de>) -> bool {
    Walk(true).deserialize(json).unwrap_or(true)
}

/// Whether the texts here count.
struct Walk(bool);

impl<'de> DeserializeSeed<'de> for Walk {
    type Value = bool;
    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<bool, D::Error> {
        json.deserialize_any(self)
    }
}
impl<'de> Visitor<'de> for Walk {
    type Value = bool;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("JSON")
    }
    fn visit_unit<E>(self) -> Result<bool, E> {
        Ok(false)
    }
    fn visit_bool<E>(self, _: bool) -> Result<bool, E> {
        Ok(false)
    }
    fn visit_i64<E>(self, _: i64) -> Result<bool, E> {
        Ok(false)
    }
    fn visit_u64<E>(self, _: u64) -> Result<bool, E> {
        Ok(false)
    }
    fn visit_f64<E>(self, _: f64) -> Result<bool, E> {
        Ok(false)
    }
    fn visit_str<E>(self, text: &str) -> Result<bool, E> {
        Ok(self.0 && saved::has_key(text))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut all: A) -> Result<bool, A::Error> {
        let mut found = false;
        while let Some(one) = all.next_element_seed(Walk(self.0))? {
            found |= one;
        }
        Ok(found)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut all: A) -> Result<bool, A::Error> {
        let mut found = false;
        while let Some(name) = all.next_key::<String>()? {
            let name = name.to_ascii_lowercase();
            found |= all.next_value_seed(Walk(name.ends_with("url") || name.ends_with("urls")))?;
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
        if serde_json::from_str::<IgnoredAny>(&value).is_ok() {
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
        out.push(format!("settings and entries of plugins whose names look like a secret: {}", secrets.join(", ")));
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
    data.settings.retain(|name, value| manifest.settings.iter().any(|s| s.name == *name && fits(s, value)));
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

/// Only the `wanted` ones, or all. The second part: what can't come back, and why.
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
        (Some(first), false) => first.text += &format!(". Can't come back: {}", bad.join(". ")),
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
        saved::amount(data.settings.len(), "setting", "settings"),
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
        // Not even “backup undo” has them.
        keys => format!("What looks like a key goes from here, and no backup has it: {}", some(keys)),
    };
    Found { id: id.into(), title: format!("Plugin: {}", clean(&m.name)), text: text.join(", "), warn }
}

pub fn restore(host: &Host, folder: &Path, wanted: Option<&[String]>) -> Result<Option<String>, String> {
    let (good, bad) = plan(host, folder, wanted)?;
    if good.is_empty() {
        return if bad.is_empty() { Ok(None) } else { Err(bad.join(". ")) };
    }
    let mut swap = saved::Swap::default();
    for c in good.iter().filter(|c| c.installs) {
        write_code(&swap.folder(host.folder.join(&c.id), &host.folder)?, &read_code(&folder.join(&c.id))?)?;
    }
    let ids: Vec<String> = good.iter().map(|c| c.id.clone()).collect();
    host.exchange(&ids, || {
        let mut swapped = None;
        let done = host.db.step(true, |db| {
            good.iter().try_for_each(|c| put(db, c, &folder.join(&c.id)))?;
            swapped = Some(swap.now()?); // Last, since after it only the end of the step can fail.
            Ok(())
        });
        done.inspect_err(|_| swapped.iter_mut().for_each(saved::Swapped::back))
    })?;
    manage::refresh(host);
    let names: Vec<String> = good.iter().map(|c| clean(&c.manifest.name)).collect();
    let mut text = format!("Plugins: {}. Each asks for its permissions first: “plugin allow {}”", names.join(", "), ids[0]);
    if host.off() {
        text += ". Plugins are off: “config” says how to switch them on";
    }
    if !bad.is_empty() {
        text += &format!(". Can't come back: {}", bad.join(". "));
    }
    Ok(Some(text))
}

/// Everything about the plugin is exchanged, and nobody has agreed to anything.
fn put(db: &Step, c: &Coming, from: &Path) -> Result<(), String> {
    let (id, mut data, new_base) = (&c.id, read_data(from)?, read_base(from)?);
    fit(&mut data, &c.manifest);
    let last = "SELECT coalesce(max(version), 0) FROM base WHERE plugin = ?1";
    let last: i64 = db.0.query_row(last, [id], |r| r.get(0)).map_err(text)?;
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
        // Higher than all before, also than what a worker in another session still has.
        let now = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_micros() as i64;
        let version = now.max(last.saturating_add(1));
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
    let choice = Choice { place: Some(c.place.clone()), ..Choice::default() };
    let value = serde_json::to_string(&choice).map_err(|e| e.to_string())?;
    db.0.execute("INSERT OR REPLACE INTO choice VALUES (?1, ?2)", params![id, value]).map_err(text).map(drop)
}

#[cfg(test)]
mod tests {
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

            let done = restore(&new, &folder, Some(&["notes".into()])).unwrap().unwrap();
            assert!(done.contains("NOTES") && !done.contains("TODO") && new.plugin("todo").is_none(), "{done}");
            restore(&new, &folder, None).unwrap();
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
        restore(&new, &w.at("backup"), None).unwrap();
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
        restore(&host, &w.at("backup"), None).unwrap();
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
        restore(&old, &w.at("backup"), None).unwrap();
        assert_eq!(stored(&old, "feeds"), [("b".to_string(), "1".to_string())]);
        // Deep or broken JSON has no way through, and costs little.
        for (text, key) in [("[".repeat(1 << 20), true), ("{".into(), true), ("[1, null, true, 2.5, {\"a\": -1}]".into(), false)] {
            assert_eq!(has_key(&mut serde_json::Deserializer::from_str(&text)), key);
        }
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
        restore(&new, &w.at("backup"), Some(&["tides".into()])).unwrap();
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
            assert!(restore(&host, &folder, None).is_err());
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
        restore(&host, &folder, None).unwrap();
        assert_eq!((stored(&host, "nice"), host.db.settings("nice").len()), (vec![("b".to_string(), "[1]".to_string())], 0));
        assert!(asks(&host, "nice"));
        // The data of a plugin with permissions was exchanged, so it has none any more. Its code is still the user's.
        assert!(asks(&host, "mine"));
        assert_eq!(fs::read_to_string(host.folder.join("mine/main.lua")).unwrap(), "mine");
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
        assert!(restore(&host, &w.at("backup"), None).unwrap_err().contains("full"));
        assert_eq!((stored(&host, "mine").len(), host.plugin("new").is_none()), (1, true));
        assert_eq!(fs::read_to_string(host.folder.join("mine/main.lua")).unwrap(), "mine");
        assert_eq!(host.plugin("mine").unwrap().status(), Status::On, "it goes on as before");
        assert_eq!(fs::read_dir(&host.folder).unwrap().count(), 1);
    }
}
