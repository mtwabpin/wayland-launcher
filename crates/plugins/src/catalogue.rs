//! `plugin get` and `plugin update`: plugins of others, from the list that comes with the launcher. Getting one runs nothing: it only lies
//! there then, and asks for its permissions like any other. The launcher never looks for anything here by itself.
mod diff;
mod disk;
mod list;

use crate::db::Choice;
use crate::host::{Host, Plugin, Status};
use crate::manifest::Manifest;
use crate::{ask, files, manage};
use diff::{Change, What};
use disk::{Draft, Fate, Left, Tree};
use launcher_core::entry::clean;
use launcher_core::page::{Body, Button, Card, Page};
use launcher_core::{Action, Activation, Block, Icon, Item, Kind, Line, Output, PageEvent, Source, Span, Tone};
use list::{Entry, Files, Here, List};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

#[cfg(feature = "testing")]
pub use list::{INSTEAD as LIST, checksum};

/// Under this name the launcher keeps where a plugin came from, among the plugin's settings: so it goes when the plugin is forgotten. No
/// setting of a plugin can have a name with this sign.
const ORIGIN: &str = "@catalogue";
const LICENCE: &str = "LICENSE";
const FORM: &str = "permissions";
/// More than this nobody reads, and an honest update doesn't need it.
const PARTS: usize = 25;

/// Where a plugin came from, and what it was then.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Origin {
    /// Its name in the list. Its id here can be another one.
    name: String,
    repository: String,
    commit: String,
    date: i64,
    licence: String,
    author: String,
    version: String,
    /// The checksums as they were in the list.
    listed: BTreeMap<String, String>,
    /// And of all files as they were written. What differs from them the user has changed.
    files: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    now: Origin,
    before: Option<Before>,
}

/// About the version that lies in `.before`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Before {
    origin: Origin,
    /// What the user had allowed it.
    choice: Choice,
    /// The stamp of its folder. “backup undo” can bring all of this back when a later update has already put another one there.
    folder: String,
}

impl Origin {
    fn new(list: &List, entry: &Entry, files: &Files) -> Origin {
        Origin {
            name: entry.name.clone(),
            repository: list.repository.clone(),
            commit: list.commit.clone(),
            date: list.date,
            licence: list.licence.clone(),
            author: entry.author.clone(),
            version: entry.version.clone(),
            listed: listed(entry),
            files: files.iter().map(|(p, t)| (p.clone(), list::checksum(t.as_bytes()))).collect(),
        }
    }
    /// Who made it and where it came from.
    fn about(&self) -> String {
        if self.commit.is_empty() {
            return RETURNED.into();
        }
        format!("By {}, licence {}, from github.com/{} at {:.7}", self.author, self.licence, self.repository, self.commit)
    }
    /// The files that the user has changed, added or deleted.
    fn edited(&self, tree: &Tree) -> Vec<String> {
        let mut all: Vec<String> = tree.others.clone();
        all.extend(tree.files.iter().filter(|(p, t)| self.files.get(*p) != Some(&list::checksum(t.as_bytes()))).map(|(p, _)| p.clone()));
        all.extend(self.files.keys().filter(|p| !tree.files.contains_key(*p)).cloned());
        all.sort();
        all.dedup();
        all
    }
}

fn listed_here(tree: &Tree) -> BTreeMap<String, String> {
    tree.files.iter().map(|(p, t)| (p.clone(), list::checksum(t.as_bytes()))).collect()
}
/// The version that is there. After a backup came back, only the plugin itself says so.
fn version(p: &Plugin, now: &Origin) -> String {
    let own = || p.manifest.as_ref().map(|m| m.version.clone()).unwrap_or_default();
    if now.version.is_empty() { own() } else { now.version.clone() }
}

fn listed(entry: &Entry) -> BTreeMap<String, String> {
    entry.files.iter().map(|f| (f.path.clone(), f.sha256.clone())).collect()
}

/// Only when its name in the list belongs to this id. So it can't pretend to be another plugin.
fn saved(host: &Host, id: &str) -> Option<Saved> {
    let saved: Saved = serde_json::from_value(host.db.settings(id).remove(ORIGIN)?).ok()?;
    (crate::kolahal::id(&saved.now.name)? == id).then_some(saved)
}

/// What a backup may have of the settings under a name with “@”: which plugin of the list this is, and nothing else. The version before the last
/// update has a choice of permissions with it, and what a backup claims about the files may come from a stranger.
pub fn portable(id: &str, name: &str, value: &str) -> Option<String> {
    // No more of it is read than this: as tables, a long list of files takes many times the memory of its text.
    #[derive(Deserialize)]
    struct Named {
        name: String,
    }
    #[derive(Deserialize)]
    struct Whose {
        now: Named,
    }
    let name = serde_json::from_str::<Whose>(value).ok().filter(|_| name == ORIGIN)?.now.name;
    let known = crate::kolahal::id(&name)? == id && List::ours().ok()?.find(&name).is_some();
    let now = Origin { name, ..Origin::default() };
    known.then(|| serde_json::to_string(&Saved { now, before: None }).ok()).flatten()
}
fn save(host: &Host, id: &str, saved: &Saved) -> Result<(), String> {
    host.db.set_setting(id, ORIGIN, &serde_json::to_value(saved).map_err(|e| e.to_string())?)
}

/// Under this name the launcher keeps what it is about to do with the folder of a plugin.
const COMING: &str = "@coming";

/// Which folder takes the place of which. It lies beside the new files until that is done. Anybody could have written it, so it only says
/// where to look: what counts is in the database.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Note {
    id: String,
    /// The stamp of the old folder, or nothing if there is none.
    from: String,
    /// That of the new one.
    to: String,
}

#[derive(Serialize, Deserialize)]
struct Step {
    note: Note,
    /// The user's choice has to go over to the new folder.
    choice: bool,
    /// What is true about the new one.
    saved: Saved,
}

impl Step {
    /// Before anything is renamed.
    fn begin(&self, host: &Host, draft: &Draft) -> Result<(), String> {
        let text = |e: serde_json::Error| e.to_string();
        host.db.set_setting(&self.note.id, COMING, &serde_json::to_value(self).map_err(text)?)?;
        host.db.sync()?;
        draft.note(&serde_json::to_string(&self.note).map_err(text)?)
    }
}

/// End or undo what a launcher was doing when it ended. Before the plugins are read, or the old version would lose its permissions.
/// Without such a thing it only looks for one folder. It never waits for a launcher in another session that is still at it.
pub fn settle(host: &Host) {
    for left in disk::left(&host.folder) {
        let note = serde_json::from_str::<Note>(&left.note()).ok();
        let Some(note) = note.filter(|n| crate::manifest::is_word(&n.id) && !n.to.is_empty() && n.from != n.to) else {
            left.delete(); // It had only begun to write.
            continue;
        };
        if finish(host, left, &note).is_err() {
            break; // Everything stays where it is, for the next time.
        }
    }
}
fn finish(host: &Host, left: Left, note: &Note) -> Result<(), String> {
    let step = host.db.settings(&note.id).remove(COMING).and_then(|s| serde_json::from_value::<Step>(s).ok()).filter(|s| s.note == *note);
    let mut fate = Err(String::new());
    // It changes no choice. So the permissions stay with the folder that the user gave them to, whatever the note says.
    host.db.change_choice(&note.id, |now| {
        let decided = now.folder == note.to || step.as_ref().is_some_and(|s| !s.choice);
        let ours = step.is_some() || !note.from.is_empty() && now.folder == note.from;
        fate = if ours { left.settle(&note.id, &note.from, &note.to, decided).map(Some) } else { Ok(None) };
        None
    })?;
    let Some(fate) = fate? else {
        left.ignore();
        return Ok(());
    };
    if fate != Fate::Old {
        host.db.sync()?; // As in `agree`.
        left.keep(&note.id, &note.from)?;
    }
    if let (Fate::New, Some(step)) = (fate, step) {
        save(host, &note.id, &step.saved)?;
    }
    host.db.sync()?;
    left.delete();
    Ok(())
}

/// For tests: the launcher ends here, as if somebody had stopped it.
#[cfg(feature = "testing")]
fn ends(at: &str) {
    if std::env::var("ENDS_AT").is_ok_and(|e| e == at) {
        std::process::exit(9);
    }
}
#[cfg(not(feature = "testing"))]
fn ends(_: &str) {}

/// Those that came from the list, by their name there.
fn mine(host: &Host) -> BTreeMap<String, (Arc<Plugin>, Saved)> {
    let all = host.plugins().into_iter().filter(|p| ours(host, p));
    all.filter_map(|p| saved(host, &p.id).map(|s| (s.now.name.clone(), (p, s)))).collect()
}
/// Does it lie in the launcher's own folder, and not somewhere that a link leads to?
fn ours(host: &Host, p: &Plugin) -> bool {
    p.place.as_os_str().is_empty() && p.folder == host.folder.join(&p.id) && !p.folder.is_symlink()
}

fn span(text: impl Into<String>, tone: Tone) -> Span {
    Span { text: clean(&text.into()), tone, bold: false }
}
fn dim(text: &str) -> Line {
    Line::toned(text, Tone::Dim)
}

// ---------- plugin get ----------

pub fn get(host: &Arc<Host>, words: &[&str], press: u64, out: &Output) -> Result<(), String> {
    let list = List::ours()?;
    match words {
        [name] if list.find(name).is_some() => install(host, &list, list.find(name).expect("just seen"), press, out),
        words => {
            show(host, &list, words, out);
            Ok(())
        }
    }
}

/// `all` shows also those that don't work here. A search does too, because it names something.
fn show(host: &Host, list: &List, words: &[&str], out: &Output) {
    let (all, words) = if words == ["all"] { (true, &[][..]) } else { (!words.is_empty(), words) };
    let found = list.search(words);
    if found.is_empty() {
        return out.dim(&format!("Nothing in the list fits “{}”. “plugin get” shows what there is", words.join(" ")));
    }
    let mine = mine(host);
    let shown: Vec<&&Entry> = found.iter().filter(|e| all || !matches!(e.here, Here::No(_))).collect();
    out.dim(&format!(
        "{} from github.com/{}, licence {}. Getting one runs nothing: it asks for its permissions first",
        count(shown.len(), "plugin"),
        list.repository,
        list.licence
    ));
    // The space in front says that what follows stays private too.
    let space = if out.private() { " " } else { "" };
    let item = |e: &&&Entry| {
        let here = mine.get(&e.name).map(|(p, _)| p);
        let (state, line) = match (here, &e.here) {
            (Some(p), _) => ("installed".into(), format!("info {}", p.id)),
            (None, Here::No(_)) => (e.here.to_string(), format!("info {}", e.name)),
            (None, _) => (e.here.to_string(), format!("get {}", e.name)),
        };
        Item {
            id: format!("{}:get:{}", crate::ID, e.name),
            title: e.name.clone(),
            subtitle: format!("{} · {state} · {}", e.title, e.about),
            icon: Icon::Builtin("plugin".into()),
            kind: Kind::Plugin,
            matched: vec![],
            score: 0,
            action: Action::Run(format!("{space}{} {line}", manage::COMMAND)),
            more: vec![],
            choice: Default::default(), // It only asks for the permissions.
            provider: String::new(),
        }
    };
    out.block(Block::List(shown.iter().map(item).collect()));
    if found.len() > shown.len() {
        out.dim(&format!("{} more don't work here. “plugin get all” shows them, with the reason", found.len() - shown.len()));
    }
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn install(host: &Arc<Host>, list: &List, entry: &Entry, press: u64, out: &Output) -> Result<(), String> {
    if let Some((p, _)) = mine(host).remove(&entry.name) {
        return Err(format!("{} is there already. “plugin update {}” says whether there is a newer version", p.name(), p.id));
    }
    if let Here::No(why) = &entry.here {
        return Err(format!("{} doesn't work here: {why}", entry.title));
    }
    free(host, &id(entry)?)?; // Before anything is fetched.
    let (files, m) = fetch(host, list, entry, out)?;
    free(host, &m.id)?;
    let saved = Saved { now: Origin::new(list, entry, &files), before: None };
    settle(host);
    disk::tidy(&host.folder);
    let draft = Draft::write(&host.folder, &files)?;
    if out.stopped() {
        return Ok(());
    }
    let note = Note { id: m.id.clone(), from: String::new(), to: files::stamp_at(&draft.folder) };
    Step { note, choice: false, saved: saved.clone() }.begin(host, &draft)?;
    ends("get noted");
    let new = draft.install(&m.id)?;
    ends("get placed");
    let kept = if new { save(host, &m.id, &saved).and_then(|()| host.db.sync()) } else { Err(taken(&m.id)) };
    match new && kept.is_err() {
        true => draft.leave(),
        false => drop(draft),
    }
    host.reload();
    manage::refresh(host);
    kept?;
    let p = host.plugin(&m.id).ok_or("the plugin can't be read")?;
    if let Status::Broken(why) = p.status() {
        return Err(why);
    }
    manage::added(host, &p, None, press, out)
}

fn taken(id: &str) -> String {
    format!("there is a plugin “{id}” already. Type “plugin remove {id} yes” if you don't need it any more")
}
/// What it is called here: “2048” isn't a word that the prompt could take for a command.
fn id(entry: &Entry) -> Result<String, String> {
    crate::kolahal::id(&entry.name).ok_or_else(|| format!("“{}” can't be the name of a plugin here", entry.name))
}
/// Can a new plugin have this id?
fn free(host: &Host, id: &str) -> Result<(), String> {
    if host.official(id).is_some() {
        return Err(format!("the launcher brings its own plugin “{id}”. Type “plugin add {id}” to use it"));
    }
    if let Some(why) = host.reserved(id) {
        return Err(why);
    }
    if host.plugin(id).is_some() {
        return Err(taken(id));
    }
    // One from another folder. Said now and not after it is installed, because forgetting that would also forget where this one is from.
    if host.db.saved_choice(id)?.place.is_some_and(|p| !p.as_os_str().is_empty()) {
        return Err(format!("an earlier plugin “{id}” left its data here. Type “plugin forget {id} yes” to delete that first"));
    }
    Ok(())
}

/// All files as they will lie in the folder, and what the plugin says about itself. Nothing is written yet.
fn fetch(host: &Host, list: &List, entry: &Entry, out: &Output) -> Result<(Files, Manifest), String> {
    let mut files = list.fetch(&host.http, entry, || out.stopped()).map_err(|e| format!("{e}. Nothing was changed"))?;
    let m = crate::kolahal::prepare(&entry.name, &mut files).map_err(|e| format!("{} can't be used here: {e}", entry.title))?;
    files.insert(LICENCE.into(), list.notice.clone());
    Ok((files, m))
}

/// What `plugin info` says about one that isn't installed.
pub fn about(host: &Host, name: &str, out: &Output) -> Option<Result<(), String>> {
    let list = List::ours().ok()?;
    let e = list.find(name)?;
    let mut lines = vec![
        Line(vec![Span { bold: true, ..span(&e.title, Tone::Normal) }, span(format!("  {}", e.version), Tone::Dim)]),
        Line::plain(&e.about),
        dim(&format!("By {}, licence {}, from github.com/{}", e.author, list.licence, list.repository)),
        dim(&format!("{}, {} KB", count(e.files.len(), "file"), e.size().div_ceil(1024))),
        dim(&format!("Its code: https://github.com/{}/tree/{}/scripts/{}", list.repository, list.commit, e.name)),
    ];
    let mut here = e.here.to_string();
    if let Some(first) = here.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    lines.push(match (&e.here, id(e).and_then(|id| free(host, &id))) {
        (Here::No(_), _) => Line::toned(&here, Tone::Warn),
        (_, Err(why)) => Line::toned(&crate::plugins::sentence(why), Tone::Warn),
        _ => Line::toned(&format!("{here}. Type “plugin get {}” to install it", e.name), Tone::Accent),
    });
    out.block(Block::Text(lines));
    Some(Ok(()))
}

/// Can this name be had? For somebody who asked for a plugin that isn't there.
pub fn knows(name: &str) -> bool {
    List::ours().is_ok_and(|l| l.find(name).is_some_and(|e| !matches!(e.here, Here::No(_))))
}

/// Who made it and where it came from, for `plugin info`.
pub fn origin(host: &Host, p: &Plugin) -> Vec<Line> {
    let Some(s) = saved(host, &p.id).filter(|_| ours(host, p)) else { return vec![] };
    let o = &s.now;
    let mut lines = vec![dim(&o.about())];
    let edited = if o.commit.is_empty() { vec![] } else { disk::read(&p.folder).map(|t| o.edited(&t)).unwrap_or_default() };
    if !edited.is_empty() {
        lines.push(dim(&format!("You changed: {}", edited.join(", "))));
    }
    lines
}

/// The user removes it: its folder, and nothing of it is left when that is interrupted.
pub fn remove(host: &Host, p: &Plugin) -> Result<(), String> {
    disk::remove(&host.folder, &p.folder)
}
/// What is left of it beside its folder.
pub fn forget(host: &Host, id: &str) -> Result<(), String> {
    disk::forget(&host.folder, id)
}

// ---------- plugin update ----------

/// A version of a plugin that could take the place of the one that is there.
struct Version {
    files: Files,
    manifest: Manifest,
    origin: Origin,
}

pub fn update(host: &Arc<Host>, args: &[&str], press: u64, out: &Output) -> Result<(), String> {
    let list = List::ours()?;
    let Some((id, more)) = args.split_first() else {
        news(host, &list, out);
        return Ok(());
    };
    let p = host.fresh(id)?.ok_or_else(|| format!("there is no plugin “{id}”. “plugin” shows what is installed"))?;
    if p.shipped {
        out.text(&format!("{} comes with the launcher and is updated with it", p.name()));
        return Ok(());
    }
    let saved = saved(host, &p.id).filter(|_| ours(host, &p));
    let saved = saved.ok_or_else(|| format!("{} didn't come from “plugin get”, so nobody knows where a newer one is", p.name()))?;
    let (new, base) = match more {
        [] => match newer(&list, &p, &saved.now) {
            Ok((Some(entry), _)) => {
                let (files, manifest) = fetch(host, &list, entry, out)?;
                (Version { origin: Origin::new(&list, entry, &files), files, manifest }, p.choice())
            }
            Ok((None, why)) | Err(why) => {
                out.text(&format!("{}: {why}", p.name()));
                return Ok(());
            }
        },
        ["back"] => earlier(host, &p, &saved)?,
        _ => return Err(format!("type “plugin update {id}”, or “plugin update {id} back” for the version before the last update")),
    };
    if out.stopped() {
        return Ok(());
    }
    if new.manifest.id != p.id {
        return Err(format!("it calls itself “{}” now. Remove {} and get the other one", new.manifest.id, p.name()));
    }
    let doubt = |e| doubt(&list, e, &saved.now, &disk::read(&p.folder).ok()?);
    let doubt = list.find(&saved.now.name).filter(|_| more.is_empty()).and_then(doubt);
    let offer = Offer::new(&p, saved, new, (base, !more.is_empty()), doubt, out.private())?;
    out.block(Block::Text([vec![offer.title()], offer.summary(), vec![dim("Nothing changes until you agree on the page")]].concat()));
    offer.ask(host, press);
    Ok(())
}

/// The version before the last update as it lies on the disk, and what it may do.
fn earlier(host: &Host, p: &Plugin, saved: &Saved) -> Result<(Version, Choice), String> {
    let folder = disk::before(&host.folder, &p.id);
    let before = saved.before.clone().filter(|b| !b.folder.is_empty() && files::stamp_at(&folder) == b.folder);
    let before = before.ok_or_else(|| format!("no earlier version of {} is kept", p.name()))?;
    let tree = disk::read(&folder)?;
    if !tree.others.is_empty() {
        let (others, at) = (tree.others.join(", "), launcher_core::paths::short(&folder));
        return Err(format!("{at} also holds {others}, which the launcher can't show. Copy what you need from there"));
    }
    let mut files = tree.files;
    let manifest = crate::kolahal::prepare(&before.origin.name, &mut files)?;
    Ok((Version { files, manifest, origin: before.origin }, returning(before.choice, &p.choice())))
}

/// What a version may do that comes back. What was off in one of the two is off: that it is on now can be for other websites. A version that
/// wasn't asked for a permission, or that nobody has agreed to, says nothing about it.
fn returning(mut then: Choice, now: &Choice) -> Choice {
    then.off = &then.left_off() | &now.left_off();
    then.allowed = &(&then.allowed | &now.allowed) - &then.off;
    match (then.asked("files"), now.asked("files")) {
        (true, true) => then.folders.retain(|f| now.folders.contains(f)),
        (true, false) => {}
        (false, _) => then.folders = now.folders.clone(),
    }
    // Keys stay whatever a version wants.
    then.keys.retain(|name, site| now.keys.get(name) == Some(site));
    then.agreed = then.agreed.or_else(|| now.agreed.clone());
    then
}

/// What the list has for a plugin that came from it. None with a sentence: it is that very one. An error: nobody knows, or it can't be used.
/// Only the files that really are there count, and not what is remembered about them: so nothing can pass for the newest version that isn't it.
fn newer<'a>(list: &'a List, p: &Plugin, now: &Origin) -> Result<(Option<&'a Entry>, String), String> {
    let entry = list.find(&now.name).ok_or("it isn't in the list any more")?;
    let tree = disk::read(&p.folder)?;
    if differs(entry, &tree).is_empty() {
        let more = if tree.others.is_empty() { String::new() } else { format!(". Not from there: {}", tree.others.join(", ")) };
        return Ok((None, format!("version {} is the newest one in the list{more}", entry.version)));
    }
    match &entry.here {
        Here::No(why) => Err(format!("version {} doesn't work here: {why}", entry.version)),
        _ => Ok((Some(entry), String::new())),
    }
}

/// The files that aren't as they are in the list. One that nobody else has counts too, because a plugin can load it, and some names go first.
/// So does a link or anything else with the ending of code.
fn differs(entry: &Entry, tree: &Tree) -> Vec<String> {
    let (theirs, mut here) = (listed(entry), listed_here(tree));
    here.remove(LICENCE);
    let code = |p: &&String| p.ends_with(".lua") || p.ends_with(".js") || *p == "plugin.toml";
    let mut all: Vec<String> = tree.others.iter().filter(code).cloned().collect();
    all.extend(theirs.iter().filter(|(p, sum)| here.get(*p) != Some(*sum)).map(|(p, _)| p.clone()));
    all.extend(here.into_keys().filter(|p| !theirs.contains_key(p)));
    all.sort();
    all.dedup();
    all
}

/// What there is to say about the version that is there, before the list's one takes its place.
fn doubt(list: &List, entry: &Entry, now: &Origin, tree: &Tree) -> Option<String> {
    if now.commit.is_empty() {
        Some(RETURNED.into())
    } else if now.listed == listed(entry) {
        Some(format!("It isn't version {} any more. Changed here: {}", now.version, differs(entry, tree).join(", ")))
    } else if list.date < now.date {
        Some(format!("Version {} came from a newer list than the one of this launcher", now.version))
    } else {
        None
    }
}
const RETURNED: &str =
    "It came back from a backup, so nobody knows whether its files are those of an older version or somebody has changed them";

/// `plugin update` alone: only compares with the list, and asks nobody.
fn news(host: &Host, list: &List, out: &Output) {
    let all = mine(host);
    let mut lines = vec![];
    for (p, saved) in all.values() {
        let entry = match newer(list, p, &saved.now) {
            Ok((Some(entry), _)) => entry,
            Ok(_) => continue,
            Err(why) => {
                lines.push(Line(vec![span(format!("{}  ", p.id), Tone::Normal), span(why, Tone::Warn)]));
                continue;
            }
        };
        let changed = if saved.now.listed == listed(entry) { ", changed here," } else { "," };
        lines.push(Line(vec![
            span(format!("plugin update {}", p.id), Tone::Accent),
            span(format!("  {} {} → {}{changed} shows what changes", p.name(), version(p, &saved.now), entry.version), Tone::Dim),
        ]));
    }
    let more = match (all.len(), lines.len()) {
        (0, _) => "No plugin here came from “plugin get”",
        (_, 0) => "All plugins from “plugin get” are the newest ones in the list",
        _ => "",
    };
    lines.extend((!more.is_empty()).then(|| Line::plain(more)));
    lines.push(dim("The list comes with the launcher, and a newer launcher brings a newer one"));
    out.block(Block::Text(lines));
}

/// The question whether a new version may take the place of the old one, with all that it changes. The user agrees to exactly this: the new
/// files stay in memory until then, and nobody can change them on the disk while the page is open.
struct Offer {
    plugin: Arc<Plugin>,
    /// What the user has decided about it until now.
    choice: Choice,
    /// What the switches on the page show at first. That is another one only on the way back.
    base: Choice,
    /// The new version is the one before the last update.
    back: bool,
    old: Tree,
    saved: Saved,
    new: Version,
    changes: Vec<Change>,
    parts: Vec<Vec<(String, String)>>,
    /// What isn't as one would expect about the old one.
    doubt: Option<String>,
    private: bool,
}

impl Offer {
    fn new(
        p: &Arc<Plugin>,
        mut saved: Saved,
        new: Version,
        (base, back): (Choice, bool),
        doubt: Option<String>,
        private: bool,
    ) -> Result<Arc<Offer>, String> {
        saved.now.version = version(p, &saved.now);
        let old = disk::read(&p.folder)?;
        let changes = diff::changes(&old.files, &new.files);
        let parts = diff::parts(&changes);
        if parts.len() > PARTS {
            let id = &p.id;
            return Err(format!(
                "this update changes more than anybody can read. To take it anyway, type “plugin remove {id} yes” and “plugin get {}”",
                saved.now.name
            ));
        }
        Ok(Arc::new(Offer { plugin: p.clone(), choice: p.choice(), base, back, old, saved, new, changes, parts, doubt, private }))
    }

    fn title(&self) -> Line {
        let (old, new) = (&self.saved.now.version, &self.new.origin.version);
        Line(vec![Span { bold: true, ..span(self.plugin.name(), Tone::Normal) }, span(format!("  {old} → {new}"), Tone::Dim)])
    }

    /// The button that agrees to all of it.
    fn yes(&self) -> &'static str {
        if self.back { "Go back" } else { "Update" }
    }

    /// What it changes, in a few lines.
    fn summary(&self) -> Vec<Line> {
        let mut lines: Vec<Line> = self.doubt.iter().map(|d| Line::toned(d, Tone::Warn)).collect();
        let now = &self.saved.now;
        let edited = if now.commit.is_empty() { vec![] } else { now.edited(&self.old) };
        if !edited.is_empty() {
            let text = format!(
                "You changed {}. The new version doesn't have that. Yours stays in {} until the next update",
                edited.join(", "),
                launcher_core::paths::short(&disk::before(self.plugin.folder.parent().unwrap_or(&self.plugin.folder), &self.plugin.id))
            );
            lines.push(Line::toned(&text, Tone::Warn));
        }
        for c in &self.changes {
            let what = match c.what {
                What::New => "new, ",
                What::Gone => "goes, ",
                What::Changed => "",
            };
            lines.push(Line(vec![
                span(format!("{}  ", c.path), Tone::Normal),
                span(format!("{what}{} added, {} removed", count(c.added, "line"), c.removed), Tone::Dim),
            ]));
        }
        if self.parts.len() > 1 {
            let (parts, yes) = (self.parts.len(), self.yes());
            let text = format!("Too much for one page. Part 1 to part {parts} have all that changes, and “{yes}” takes all of them");
            lines.push(Line::toned(&text, Tone::Warn));
        }
        if let Some(old) = &self.choice.agreed {
            let new = self.new.manifest.permissions.more_than(old);
            let (wants, left_off) = (self.new.manifest.permissions.wants(), self.base.left_off());
            for w in wants.iter().filter(|w| new.contains(&w.id)) {
                let what =
                    if left_off.contains(w.id) { "It wants more, but you switched it off, and it stays off" } else { "New permission" };
                lines.push(Line(vec![span(format!("{what}: {}  ", w.title), Tone::Warn), span(w.text(), Tone::Dim)]));
            }
            if new.is_empty() {
                lines.push(dim("It asks for no more permissions than before"));
            }
        }
        lines
    }

    fn ask(self: Arc<Self>, host: &Arc<Host>, press: u64) {
        let me = self.clone();
        let id = host.own_page(Arc::new(move |host, id, event, activation| me.event(host, id, event, activation)));
        self.page(host, id, 0, press, None);
    }

    fn page(&self, host: &Host, id: u64, tab: usize, press: u64, problem: Option<&str>) {
        let Some(engine) = host.engine().upgrade() else { return };
        let card = |id: String, title: &str, body| Card { id, title: title.into(), column: 0, body };
        let mut text: Vec<Line> = problem.iter().map(|p| Line::toned(p, Tone::Error)).collect();
        text.extend(self.summary());
        let o = &self.new.origin;
        text.push(dim(&o.about()));
        // Whoever hasn't agreed to anything yet is asked as for a new plugin, after the update.
        let fields = if self.choice.agreed.is_some() { ask::fields(&self.new.manifest, &self.base) } else { vec![] };
        let mut cards =
            vec![card("about".into(), "", Body::Text(text)), card(FORM.into(), "", Body::Form { fields, submit: self.yes().into() })];
        let part = self.parts.get(tab).into_iter().flatten().enumerate();
        cards.extend(part.map(|(i, (path, text))| {
            card(format!("code{i}"), path, Body::Code { text: text.clone(), language: "+ is new, - goes".into() })
        }));
        let tabs = if self.parts.len() > 1 { (1..=self.parts.len()).map(|n| format!("Part {n}")).collect() } else { vec![] };
        let page = Page {
            id,
            press,
            // The window looks twice at a yes on such a page.
            by: ask::BY.into(),
            title: match self.back {
                true => format!("Take {} back to {}?", self.plugin.quoted(), o.version),
                false => format!("Update {} to {}?", self.plugin.quoted(), o.version),
            },
            tabs,
            tab,
            columns: 1,
            cards,
            buttons: vec![Button { id: "later".into(), label: "Not now".into(), tone: Tone::Normal }],
            ..Page::default()
        };
        engine.page(crate::ID, page);
    }

    fn event(&self, host: &Arc<Host>, id: u64, event: PageEvent, activation: &Activation) {
        match event {
            PageEvent::Closed => host.forget_page(id),
            PageEvent::Button(b) if b == "later" => crate::page::close(host, id),
            PageEvent::Tab(tab) if tab < self.parts.len() => self.page(host, id, tab, activation.press, None),
            PageEvent::Submit { card, values } if card == FORM => match self.agree(host, &values) {
                Err(problem) => self.page(host, id, 0, activation.press, Some(&problem)),
                Ok(()) => {
                    crate::page::close(host, id);
                    self.done(host, activation);
                }
            },
            _ => {}
        }
    }

    /// Exchange the two versions, and take over what the user allows the new one. Either both or nothing.
    fn agree(&self, host: &Host, values: &BTreeMap<String, Value>) -> Result<(), String> {
        let id = &self.plugin.id;
        let changed = || format!("{} changed while you were reading. Type “plugin update {id}” again", self.plugin.name());
        let agreed = match self.choice.agreed {
            Some(_) => Some(ask::answer(host, &self.new.manifest, values, &self.base)?),
            None => None,
        };
        settle(host);
        disk::tidy(&host.folder);
        let draft = Draft::write(&host.folder, &self.new.files)?;
        let stamp = files::stamp_at(&draft.folder);
        let before = Before { origin: self.saved.now.clone(), choice: self.choice.clone(), folder: self.plugin.stamp.clone() };
        let mut saved = Saved { now: self.new.origin.clone(), before: Some(before) };
        let note = Note { id: id.clone(), from: self.plugin.stamp.clone(), to: stamp.clone() };
        Step { note, choice: agreed.is_some(), saved: saved.clone() }.begin(host, &draft)?;
        ends("update noted");
        let mut swapped = Err(changed());
        // While nobody else can decide anything about it, also not in another session.
        let step = || {
            let kept = host.db.change_choice(id, |now| {
                let same = self.choice.agreed.is_none() || now == self.choice;
                if !same || disk::read(&self.plugin.folder).as_ref() != Ok(&self.old) {
                    return None;
                }
                swapped = draft.check().and_then(|()| draft.exchange(id));
                ends("update exchanged");
                if swapped.is_err() {
                    return None;
                }
                let Some(new) = agreed else {
                    // It asks later, and has to know then what was off in the version that comes back.
                    let off = &now.off | &self.base.off;
                    return (off != now.off).then(|| Choice { off, ..now });
                };
                // One that the user has switched off stays off.
                Some(Choice { on: self.choice.on, folder: stamp, ..new })
            });
            if kept.is_err() && draft.swapped() {
                draft.exchange(id)?; // Or the next start of the launcher does it.
            }
            kept
        };
        host.still(&self.plugin, step).unwrap_or(Ok(()))?;
        swapped?;
        ends("update decided");
        // From here on it is done. What fails now only costs the way back, until the launcher starts again. The choice has to be on the disk before
        // the old folder leaves its place: after a power cut nobody could go back to it.
        let kept = host.db.sync().and_then(|()| draft.keep(id));
        ends("update kept");
        if kept.is_err() {
            saved.before = None;
        }
        let saved = save(host, id, &saved).and_then(|()| host.db.sync());
        ends("update saved");
        if kept.is_ok() && saved.is_ok() {
            draft.done();
        }
        host.reload();
        manage::refresh(host);
        saved
    }

    fn done(&self, host: &Arc<Host>, activation: &Activation) {
        let (Some(engine), Some(p)) = (host.engine().upgrade(), host.plugin(&self.plugin.id)) else { return };
        let source = Source::Plugin { id: p.id.clone(), why: "you agreed".into() };
        let out = if self.private { engine.private_entry(p.name(), source) } else { engine.entry(p.name(), source) };
        let mut lines = vec![Line::plain(&format!("{} is version {} now", p.name(), self.new.origin.version))];
        if saved(host, &p.id).is_some_and(|s| s.before.is_some()) {
            lines.push(dim(&format!("“plugin update {} back” returns to {}", p.id, self.saved.now.version)));
        }
        out.block(Block::Text(lines));
        if let Status::Asks(_) = p.status() {
            ask::show(host, &p, None, activation.press, &out);
        }
        let result = if let Status::Broken(why) = p.status() { Err(why) } else { Ok(()) };
        engine.finish(&out, result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_backup_may_say() {
        let says = |id: &str, name: &str, value: &str| portable(id, name, value);
        let full = r#"{"now":{"name":"weather","commit":"x","date":9,"version":"9","files":{"a":"b"}},"before":{"choice":{"on":true,"allowed":["exec"]}}}"#;
        let left = says("k-weather", ORIGIN, full).unwrap();
        assert!(!["exec", "\"x\"", "\"b\"", "9"].iter().any(|t| left.contains(t)), "{left}");
        assert_eq!(serde_json::from_str::<Saved>(&left).unwrap().now, Origin { name: "weather".into(), ..Origin::default() });
        assert_eq!(says("k-weather", ORIGIN, &left), Some(left.clone()), "the second time it is the same");
        let only_the_name = r#"{"now":{"name":"weather","files":7},"before":[{}]}"#;
        assert_eq!(says("k-weather", ORIGIN, only_the_name), Some(left), "nothing else is even read");
        let strange = r#"{"now":{"name":"no-such-plugin"}}"#;
        for (id, name, value) in [
            ("tides", ORIGIN, full),
            ("weather", ORIGIN, full),
            ("k-weather", COMING, full),
            ("k-weather", "city", full),
            ("k-weather", ORIGIN, "[]"),
            ("no-such-plugin", ORIGIN, strange),
            ("k-weather", ORIGIN, "{}"),
            ("k-weather", ORIGIN, "nothing"),
        ] {
            assert_eq!(says(id, name, value), None, "{id} {name} {value}");
        }
    }

    /// Can everything in the list be installed? To be asked after `tools/catalogue`, with the same copy of the collection:
    /// COPY=<folder> cargo test -p launcher-plugins --lib everything_in_the_list -- --ignored
    #[test]
    #[ignore = "needs a copy of the collection"]
    fn everything_in_the_list() {
        let copy = std::path::PathBuf::from(std::env::var_os("COPY").expect("COPY says where it is"));
        let mut ids = std::collections::BTreeSet::new();
        for e in &List::ours().unwrap().plugins {
            let read = |f: &list::File| {
                let text = std::fs::read_to_string(copy.join("scripts").join(&e.name).join(&f.path)).unwrap();
                assert_eq!(list::checksum(text.as_bytes()), f.sha256, "{} {}", e.name, f.path);
                (f.path.clone(), text)
            };
            let mut files: Files = e.files.iter().map(read).collect();
            let m = crate::kolahal::prepare(&e.name, &mut files).unwrap_or_else(|why| panic!("{}: {why}", e.name));
            assert_eq!(id(e).as_ref(), Ok(&m.id));
            assert!(ids.insert(m.id.clone()), "{} twice", m.id);
        }
        println!("{} plugins", ids.len());
    }
}
