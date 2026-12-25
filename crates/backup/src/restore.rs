//! Bringing one back. The file may come from anybody: it is unpacked into a folder of its own first, with limits, and each part of the launcher
//! says what it finds there. Nothing is replaced before the user has agreed and a copy of everything as it is now lies on the disk.
use crate::archive::{LIMITS, unpack};
use crate::make::{self, ABOUT, About, FORMAT, Goal, Work, label, plain};
use crate::record::{Made, Record, Turn};
use launcher_core::entry::clean;
use launcher_core::{Engine, Found, NAME, paths};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The copy that is made before something is replaced. There is only one.
pub const BEFORE: &str = "before-restore.tar.gz";

/// A backup that was unpacked and looked into. Its files go when this goes.
pub struct Opened {
    pub path: PathBuf,
    pub about: About,
    /// The copy from before the last time, unchanged. So whatever is in it was here.
    pub undo: bool,
    pub pieces: Vec<Piece>,
    /// Parts that can't come back, and why.
    pub useless: Vec<String>,
    root: PathBuf,
    _work: Work,
}

/// Something that the user can choose.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    /// The part of the launcher that it belongs to.
    pub part: String,
    /// None: the part as a whole.
    pub id: Option<String>,
    pub title: String,
    pub text: String,
    pub warn: String,
}

impl Piece {
    /// The name of its switch on the page.
    pub fn field(&self) -> String {
        format!("{}/{}", self.part, self.id.as_deref().unwrap_or_default())
    }
}

pub fn open(engine: &Engine, place: &Path, path: &Path, stop: &dyn Fn() -> bool) -> Result<Opened, String> {
    let shown = paths::short(path);
    // A named pipe would wait for its other end, and a device may never end.
    let flags = rustix::fs::OFlags::NONBLOCK.bits() as i32;
    let file = OpenOptions::new().read(true).custom_flags(flags).open(path).map_err(|e| format!("{shown}: {e}"))?;
    let meta = file.metadata().map_err(|e| format!("{shown}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{shown} isn't a file"));
    }
    if meta.len() > LIMITS.bytes {
        return Err(format!("{shown} is larger than any backup"));
    }
    let undo = Record::read(place).before.is_some_and(|m| m.path() == path && make::ours(&m));
    let work = Work::new(place)?;
    unpack(file, &work.path, LIMITS, stop).map_err(|e| format!("{shown} can't be used: {e}"))?;
    let root = root(&work.path).ok_or_else(|| format!("{shown} isn't a backup of {NAME}: there is no {ABOUT} in it"))?;
    let about = about(&root.join(ABOUT)).map_err(|e| format!("{shown}: {e}"))?;

    let (mut pieces, mut useless) = (vec![], vec![]);
    let mut parts: Vec<_> = fs::read_dir(&root).map_err(|e| e.to_string())?.flatten().filter(|e| e.path().is_dir()).collect();
    parts.sort_by_key(|e| (e.file_name() != "core", e.file_name()));
    for entry in parts {
        let name = entry.file_name().to_string_lossy().into_owned();
        let found = if plain(&name) { engine.look(&name, &entry.path()) } else { Err("this isn't a part of it".into()) };
        match found {
            Ok(all) if all.is_empty() => {
                pieces.push(Piece { title: label(&name), part: name, id: None, text: String::new(), warn: String::new() })
            }
            Ok(all) => pieces.extend(all.into_iter().map(|f| piece(&name, f))),
            Err(why) => useless.push(format!("{}: {}", clean(&label(&name)), clean(&why))),
        }
    }
    if pieces.is_empty() {
        let why = useless.first().map(|w| format!(": {w}")).unwrap_or_default();
        return Err(format!("there is nothing in {shown} that can come back{why}"));
    }
    Ok(Opened { path: path.into(), about, undo, pieces, useless, root, _work: work })
}

/// The words come from us, but perhaps with names out of the file in them.
fn piece(part: &str, found: Found) -> Piece {
    let Found { id, title, text, warn } = found;
    let text = text.lines().map(clean).collect::<Vec<_>>().join("\n");
    Piece { part: part.into(), id: Some(id), title: clean(&title), text, warn: clean(&warn) }
}

/// The folder with `about.json`: at the top, or in the only folder there.
fn root(work: &Path) -> Option<PathBuf> {
    let folders = || fs::read_dir(work).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir());
    let one = Some(work.to_path_buf()).filter(|w| w.join(ABOUT).is_file());
    one.or_else(|| folders().next().filter(|f| folders().count() == 1 && f.join(ABOUT).is_file()))
}

fn about(file: &Path) -> Result<About, String> {
    if fs::metadata(file).map_err(|e| e.to_string())?.len() > 1 << 20 {
        return Err(format!("its {ABOUT} is too large"));
    }
    let text = fs::read(file).map_err(|e| e.to_string())?;
    let about: About =
        serde_json::from_slice(&text).map_err(|e| format!("its {ABOUT} can't be read: {}", launcher_core::saved::short(&e)))?;
    match about.format {
        FORMAT => Ok(about),
        0 => Err(format!("it isn't a backup of {NAME}")),
        _ => Err(format!("a newer {NAME} made it, and this one can't read it")),
    }
}

/// What came of it, for the log.
#[derive(Debug, Default, PartialEq)]
pub struct Done {
    pub good: Vec<String>,
    pub bad: Vec<String>,
}

/// `wanted`: names of switches (`Piece::field`). First a copy of everything. Without a whole one nothing is replaced.
pub fn restore(engine: &Engine, place: &Path, opened: &Opened, wanted: &BTreeSet<String>) -> Result<Done, String> {
    let _turn = Turn::take(place, Duration::from_secs(60), &|| false)?;
    let chosen: Vec<&Piece> = opened.pieces.iter().filter(|p| wanted.contains(&p.field())).collect();
    if chosen.is_empty() {
        return Err("nothing was chosen".into());
    }
    let mut parts = BTreeMap::<&str, Vec<String>>::new();
    for piece in chosen {
        parts.entry(&piece.part).or_default().extend(piece.id.clone());
    }
    let nothing = |why: String| format!("nothing was replaced, because a copy of how it is now couldn't be made: {why}");
    let fresh = place.join("before-restore.new");
    let before = make::make(engine, place, &Goal::Fixed(&fresh), true, &|| false).map_err(nothing)?;
    // The other parts stay as they are, so they need no copy.
    if let Some((id, why)) = before.missing.iter().find(|(id, _)| parts.contains_key(id.as_str())) {
        let _ = fs::remove_file(&fresh);
        return Err(nothing(format!("{}: {why}", label(id))));
    }
    // Only now the older copy goes.
    fs::rename(&fresh, place.join(BEFORE)).map_err(|e| nothing(e.to_string()))?;
    let made = Made { name: BEFORE.into(), ..before.made };
    Record { before: Some(made), ..Record::read(place) }.write(place).map_err(nothing)?;
    let mut done = Done::default();
    for (id, result) in engine.restore(|id| Some((opened.root.join(id), parts.get(id)?.clone()))) {
        match result {
            Ok(text) => done.good.push(text.unwrap_or_else(|| label(&id))),
            Err(why) => done.bad.push(format!("{} stays as it was: {why}", label(&id))),
        }
    }
    Ok(done)
}

/// The copy from before the last time, if there is one.
pub fn before(record: &Record) -> Option<&Made> {
    record.before.as_ref().filter(|m| m.path().is_file())
}
