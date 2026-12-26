//! Bringing one back. The file may come from anybody: it is unpacked into a folder of its own first, with limits, and each part of the launcher
//! says what it finds there. Nothing is replaced before the user has agreed, and each part first writes down how it is now (`undo.rs`).
use crate::archive::{LIMITS, unpack};
use crate::make::{ABOUT, About, FORMAT, Work, label, plain};
use crate::undo;
use launcher_core::entry::clean;
use launcher_core::{Engine, Found, NAME, paths};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// A backup that was unpacked and looked into. Its files go when this goes.
pub struct Opened {
    pub path: PathBuf,
    pub about: About,
    pub pieces: Vec<Piece>,
    /// Parts that can't come back, and why.
    pub useless: Vec<String>,
    pub root: PathBuf,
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
    /// What has no room in `text`.
    pub more: Vec<String>,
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
    let work = Work::new(place)?;
    // Only what a part of the launcher will look at.
    let has = |part: Option<&std::ffi::OsStr>| part.and_then(|p| p.to_str()).is_some_and(|p| plain(p) && engine.has(p));
    let wants = |name: &Path| {
        let names: Vec<_> = name.iter().collect();
        (names.len() <= 2 && names.last().is_some_and(|n| *n == ABOUT))
            || (names.len() > 1 && has(names.first().copied()))
            || (names.len() > 2 && has(names.get(1).copied()))
    };
    let other = unpack(file, &work.path, LIMITS, &wants, stop).map_err(|e| format!("{shown} can't be used: {e}"))?;
    let root = root(&work.path).ok_or_else(|| format!("{shown} isn't a backup of {NAME}: there is no {ABOUT} in it"))?;
    let about = about(&root.join(ABOUT)).map_err(|e| format!("{shown}: {e}"))?;

    let (mut pieces, mut useless) = (vec![], vec![]);
    let mut parts: Vec<_> = fs::read_dir(&root).map_err(|e| e.to_string())?.flatten().filter(|e| e.path().is_dir()).collect();
    parts.sort_by_key(|e| (e.file_name() != "core", e.file_name()));
    for entry in parts {
        let name = entry.file_name().to_string_lossy().into_owned();
        match engine.look(&name, &entry.path()) {
            Ok(all) if all.is_empty() => {
                pieces.push(Piece { title: label(&name), part: name, id: None, text: String::new(), warn: String::new(), more: vec![] })
            }
            Ok(all) => pieces.extend(all.into_iter().map(|f| piece(&name, f))),
            Err(why) => useless.push(format!("{}: {}", clean(&label(&name)), clean(&why))),
        }
    }
    let top = root.strip_prefix(&work.path).unwrap_or(Path::new(""));
    let mut names: Vec<String> =
        other.iter().filter_map(|p| Some(p.strip_prefix(top).ok()?.iter().next()?.to_string_lossy().into_owned())).collect();
    names.dedup();
    useless.extend(names.iter().map(|name| {
        let why = if plain(name) { "nobody here knows this part" } else { "this isn't a part of it" };
        format!("{}: {why}", clean(&label(name)))
    }));
    if pieces.is_empty() {
        let why = useless.first().map(|w| format!(": {w}")).unwrap_or_default();
        return Err(format!("there is nothing in {shown} that can come back{why}"));
    }
    Ok(Opened { path: path.into(), about, pieces, useless, root, _work: work })
}

impl Opened {
    /// The launcher ends, and nobody waits until thousands of files are deleted. The next start does that: `record::care` is there.
    pub fn leave(self) {
        std::mem::forget(self);
    }
}

/// The words come from us, but perhaps with names out of the file in them.
fn piece(part: &str, found: Found) -> Piece {
    let Found { id, title, text, warn, more } = found;
    let text = text.lines().map(clean).collect::<Vec<_>>().join("\n");
    let more = more.iter().map(|line| clean(line)).collect();
    Piece { part: part.into(), id: Some(id), title: clean(&title), text, warn: clean(&warn), more }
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

/// `wanted`: names of switches (`Piece::field`). Only while holding `Turn`, and after `undo::settle`.
pub fn restore(engine: &Engine, place: &Path, opened: &Opened, wanted: &BTreeSet<String>) -> Result<undo::Done, String> {
    let mut parts = BTreeMap::<String, Vec<String>>::new();
    for piece in opened.pieces.iter().filter(|p| wanted.contains(&p.field())) {
        parts.entry(piece.part.clone()).or_default().extend(piece.id.clone());
    }
    if parts.is_empty() {
        return Err("nothing was chosen".into());
    }
    let what = format!("backup restore {}", paths::short(&opened.path));
    undo::change(engine, place, &what, parts.keys(), |keeps| {
        let all = engine.restore(|id| Some((opened.root.join(id), parts.get(id)?.clone(), keeps.get(id)?.clone())));
        all.into_iter().map(|(id, done)| (id.clone(), done.map(|text| text.or_else(|| Some(label(&id)))))).collect()
    })
}
