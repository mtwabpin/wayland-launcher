//! `storage [<folder>]`: room on the disks, and what takes the most in the home folder. It only looks, nothing is deleted.
use crate::disks::{self, Disk, Mount};
use crate::folders::{self, Room};
use crate::words::{count, size};
use crate::world::World;
use launcher_core::{Action, Block, Choice, Icon, Item, Kind, Line, Output, Tone};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MOST: usize = 12;
/// The progress changes this often.
const PACE: Duration = Duration::from_millis(250);

pub fn show(world: &World, folder: &str, out: &Output) -> Result<(), String> {
    let mounts = disks::mounts(world);
    if !folder.is_empty() {
        let folder = named(world, folder);
        if !folder.is_dir() {
            return Err("there is no such folder".into());
        }
        if disks::of(&mounts, &folder).is_some_and(Mount::far) {
            out.dim("This folder is on another computer, so it can take a while");
        }
        return look(world, &mounts, &folder, out);
    }
    let disks = disks::disks(world, &mounts, out);
    for disk in &disks {
        out.block(bar(world, disk));
    }
    let far: Vec<String> = mounts.iter().filter(|m| m.far()).map(|m| world.short(&m.place)).collect();
    if !far.is_empty() {
        out.dim(&format!("On other computers, so not asked: {}", far.join(", ")));
    }
    look(world, &mounts, &world.home, out)
}

/// "~/Videos", a whole path, or one from the home folder on.
fn named(world: &World, text: &str) -> PathBuf {
    match text.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => world.home.join(rest.trim_start_matches('/')),
        _ => world.home.join(text),
    }
}

fn bar(world: &World, disk: &Disk) -> Block {
    let mut places: Vec<String> = disk.places.iter().map(|p| world.short(p)).collect();
    let home = disk.places.iter().any(|p| world.home.starts_with(p));
    let more = places.len().saturating_sub(2);
    places.truncate(2);
    let mut place = places.join(", ");
    if more > 0 {
        place += &format!(" and {more} more");
    }
    // The first disk is the one with the home folder, but that isn't always to see from the names.
    if home && !disk.places.contains(&world.home) && disk.places.len() == 1 && disk.places[0] != Path::new("/") {
        place += ", with your home folder";
    }
    match disk.size {
        Some(all) if all > 0 => Block::Progress {
            value: 1.0 - disk.free as f32 / all as f32,
            label: format!("{} free of {}  ·  {place}", size(disk.free), size(all)),
        },
        _ => Block::Text(vec![Line::plain(&format!("{} free  ·  {place}", size(disk.free)))]),
    }
}

/// The largest folders in this one, looked for while the numbers go up.
fn look(world: &World, mounts: &[Mount], folder: &Path, out: &Output) -> Result<(), String> {
    let name = world.short(folder);
    // How much there is altogether is only known when this folder is a file system of its own.
    let real = folder.canonicalize().unwrap_or_else(|_| folder.into());
    let expected = mounts.iter().find(|m| m.place == real).and_then(Mount::used).filter(|b| *b > 0);
    let label = |bytes: u64, files: u64| format!("Looking through {name}: {} in {files} files so far", size(bytes));
    let progress = |bytes: u64, files: u64| match expected {
        Some(all) => Block::Progress { value: (bytes as f32 / all as f32).min(0.99), label: label(bytes, files) },
        None => Block::Text(vec![Line::toned(&label(bytes, files), Tone::Dim)]),
    };
    let at = out.block(progress(0, 0));
    let mut told = Instant::now();
    let room = folders::room_quietly(folder, &mut |bytes, files| {
        if told.elapsed() >= PACE {
            told = Instant::now();
            out.set(at, progress(bytes, files));
        }
        !out.stopped()
    });
    let room = room.map_err(|why| format!("this folder can’t be read: {why}"))?;
    if !room.whole {
        out.set(at, Block::Text(vec![Line::toned(&format!("Stopped after {} files", room.files), Tone::Dim)]));
        return Ok(());
    }
    let files = count(room.files as usize, "file", "files");
    out.set(at, Block::Text(vec![Line::plain(&format!("{name} takes {} with {files}", size(room.bytes)))]));
    let all = largest(mounts, folder, &room);
    let (shown, rest) = all.split_at(all.len().min(MOST));
    if !shown.is_empty() {
        out.block(Block::List(shown.iter().map(|b| b.item(world)).collect()));
    }
    let notes = notes(&room, rest);
    if !notes.is_empty() {
        out.dim(&notes.join("\n"));
    }
    Ok(())
}

/// A folder in the one that somebody asked about.
struct Below {
    path: PathBuf,
    /// None: it isn't known.
    bytes: Option<u64>,
    /// On another disk, or another part of this one: not counted together with the others.
    apart: bool,
}

fn largest(mounts: &[Mount], folder: &Path, room: &Room) -> Vec<Below> {
    let real = folder.canonicalize().unwrap_or_else(|_| folder.into());
    let counted = room.folders.iter().filter(|f| f.1 > 0);
    let counted = counted.map(|(path, bytes)| Below { path: folder.join(path), bytes: Some(*bytes), apart: false });
    // Nobody looks into these, but a whole file system knows itself how full it is.
    let apart = room.apart.iter().map(|path| {
        let bytes = mounts.iter().find(|m| m.place == real.join(path)).and_then(Mount::used);
        Below { path: folder.join(path), bytes, apart: true }
    });
    let mut all: Vec<Below> = counted.chain(apart).collect();
    all.sort_by_key(|b| std::cmp::Reverse(b.bytes.unwrap_or_default()));
    all
}

impl Below {
    /// Enter looks into it.
    fn item(&self, world: &World) -> Item {
        let title = world.short(&self.path);
        let about = self.bytes.map_or("size not known".into(), size);
        Item {
            id: format!("folder:{title}"),
            subtitle: if self.apart { format!("{about}, a file system of its own and not counted above") } else { about },
            icon: Icon::Builtin("file".into()),
            kind: Kind::Command,
            matched: vec![],
            score: 0,
            // One with odd signs in its name can't be typed.
            action: match self.path.to_str().filter(|p| launcher_core::entry::clean(p) == **p) {
                Some(_) => Action::Run(format!("storage {}", quoted(&title))),
                None => Action::Copy(title.clone()),
            },
            more: vec![],
            choice: Choice::Free,
            provider: String::new(),
            title,
        }
    }
}

fn notes(room: &Room, rest: &[Below]) -> Vec<String> {
    let mut notes = vec![];
    if !rest.is_empty() {
        let bytes = rest.iter().filter_map(|b| b.bytes).sum();
        notes.push(format!("{} with {} together", count(rest.len(), "smaller folder", "smaller folders"), size(bytes)));
    }
    if room.direct >= 1_000_000 {
        notes.push(format!("{} in files that are in no folder there", size(room.direct)));
    }
    if room.closed > 0 {
        notes.push(format!("{} can't be read, so what is in there isn't counted", count(room.closed, "folder", "folders")));
    }
    notes
}

/// One word of a command line, whatever is in it.
fn quoted(path: &str) -> String {
    if path.chars().all(|c| c.is_alphanumeric() || "~/._-+,".contains(c)) {
        return path.into();
    }
    format!("\"{}\"", path.replace('\\', "\\\\").replace('"', "\\\""))
}
