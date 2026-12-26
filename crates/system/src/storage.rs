//! `storage [<folder>]`: room on the disks, and what takes the most in the home folder. It only looks, nothing is deleted.
use crate::disks::{Disk, Mount};
use crate::folders::{self, Room};
use crate::look::{BUSY, Look, No};
use crate::words::{count, escaped, size, time};
use crate::world::World;
use launcher_core::entry::clean;
use launcher_core::{Action, Block, Choice, Icon, Item, Kind, Line, Output, Tone};
use std::cell::Cell;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

const MOST: usize = 12;
/// The progress changes this often.
const PACE: Duration = Duration::from_millis(250);
/// After so long without a sign the user reads that it waits.
const QUIET: Duration = Duration::from_secs(2);
/// File systems below a folder that are asked how full they are.
const APART: usize = 30;

pub fn show(world: &Arc<World>, folder: &str, out: &Output) -> Result<(), String> {
    let look = Look::new(world, out);
    let folder = named(world, folder);
    if folder == world.home {
        for disk in look.mounts.disks(&look) {
            out.block(bar(world, &disk));
        }
        let mut far: Vec<String> = look.mounts.far().take(MOST + 1).map(|m| world.short(&m.place)).collect();
        if far.len() > MOST {
            far[MOST] = "…".into();
        }
        if !far.is_empty() {
            out.dim(&format!("On other computers, so not asked: {}", far.join(", ")));
        }
    }
    largest_in(&look, &folder)?;
    look.end();
    Ok(())
}

/// "~/Videos", a whole path, or one from the home folder on.
fn named(world: &World, text: &str) -> PathBuf {
    match text.strip_prefix('~') {
        _ if text.is_empty() => world.home.clone(),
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
            value: (1.0 - disk.free as f32 / all as f32).clamp(0.0, 1.0),
            label: format!("{} free of {}  ·  {place}", size(disk.free), size(all)),
        },
        _ => Block::Text(vec![Line::plain(&format!("{} free  ·  {place}", size(disk.free)))]),
    }
}

/// The largest folders in this one, looked for while the numbers go up.
fn largest_in(look: &Look, folder: &Path) -> Result<(), String> {
    let (world, out) = (look.world, look.out);
    let name = world.short(folder);
    let silent = |mount: Option<&Mount>| {
        let place = mount.map(|m| world.short(&m.place)).filter(|p| *p != name).map(|p| format!(", which is on {p},")).unwrap_or_default();
        let why = match mount {
            Some(m) if m.far() => ". It is on another computer, which may be off or out of reach",
            Some(m) if m.slow() => ". It may be on another computer, or the program behind it hangs",
            _ => ". The disk may be asleep, very busy or broken",
        };
        format!("{name}{place} doesn't answer{why}")
    };
    let Some(real) = look.real(folder) else {
        return match () {
            () if out.stopped() => Ok(()),
            () if look.busy() => Err(BUSY.into()),
            () => Err(silent(look.mounts.of(folder))),
        };
    };
    let mount = look.mounts.of(&real);
    // How much there is altogether is only known when this folder is a file system of its own.
    let all = look.mounts.at(&real).and_then(|m| m.used(look)).filter(|b| *b > 0);
    let progress = |bytes: u64, files: u64, quiet: bool| {
        let label = match files {
            _ if quiet => format!("Waiting for an answer from {name}"),
            files => format!("Looking through {name}: {} in {} so far", size(bytes), count(files as usize, "file", "files")),
        };
        match all {
            Some(all) => Block::Progress { value: (bytes as f32 / all as f32).min(0.99), label },
            None => Block::Text(vec![Line::toned(&label, Tone::Dim)]),
        }
    };
    // Only what takes a while needs a line about it, and a folder that isn't there says so at once.
    let at = Cell::new(None);
    let show = |block: Block| match at.get() {
        Some(at) => out.set(at, block),
        None => at.set(Some(out.block(block))),
    };
    let (mut told, mut last, mut beats, mut heard) = (Instant::now(), 0, 0, Instant::now());
    let mut watch = |pulse: &crate::look::Pulse| {
        let (bytes, files) = (pulse.bytes.load(Relaxed), pulse.files.load(Relaxed));
        last = files;
        // Folders and links aren't files, so by those alone it would seem that nothing happens.
        if pulse.beats() != beats {
            (beats, heard) = (pulse.beats(), Instant::now());
        }
        if told.elapsed() >= PACE {
            told = Instant::now();
            if at.get().is_none() && mount.is_some_and(Mount::far) {
                out.dim("This folder is on another computer, so it can take a while");
            }
            show(progress(bytes, files, heard.elapsed() > QUIET));
        }
    };
    let (mounted, top) = (look.mounts.below(&real), real.clone());
    let failed = |why: String| {
        // It doesn't look through anything any more.
        if at.get().is_some() {
            show(Block::Text(vec![]));
        }
        Err(why)
    };
    // It goes on when the window closes: the user has asked for it and finds the answer in the log, as with a `$` command. But not for ever.
    let longest = world.longest;
    let work = move |pulse: &crate::look::Pulse| {
        pulse.within(longest);
        folders::room(&top, &mounted, pulse)
    };
    let room = match look.watched(&real, &mut watch, work) {
        Ok(Ok(room)) => room,
        Ok(Err(e)) => {
            return failed(match e.kind() {
                ErrorKind::NotFound => "there is no such folder".into(),
                ErrorKind::NotADirectory => "this isn't a folder".into(),
                ErrorKind::PermissionDenied => "you may not look into this folder".into(),
                _ => format!("this folder can't be read: {e}"),
            });
        }
        Err(No::Stopped) => {
            show(Block::Text(vec![Line::toned(&format!("Stopped after {}", count(last as usize, "file", "files")), Tone::Dim)]));
            return Ok(());
        }
        Err(No::Silent) => return failed(silent(mount)),
        Err(No::Busy) => return failed(BUSY.into()),
    };
    let files = count(room.files as usize, "file", "files");
    let more = if room.whole { "" } else { "more than " };
    show(Block::Text(vec![Line::plain(&format!("{name} takes {more}{} with {files}", size(room.bytes)))]));
    let (all, small) = largest(look, folder, &real, &room);
    if !all.is_empty() {
        out.block(Block::List(all.iter().map(|b| b.item(world)).collect()));
    }
    let mut notes = notes(&room, small);
    if !room.whole {
        notes.insert(
            0,
            format!("After {} it ended by itself, so there is more than this. A smaller folder takes less time", time(world.longest)),
        );
    }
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

/// Those for the list, and how many smaller ones there are with how much in them.
fn largest(look: &Look, folder: &Path, real: &Path, room: &Room) -> (Vec<Below>, (usize, u64)) {
    let counted = room.folders.iter().filter(|f| f.1 > 0);
    let counted = counted.map(|(path, bytes)| Below { path: folder.join(path), bytes: Some(*bytes), apart: false });
    // Nobody looks into these, but a whole file system knows itself how full it is.
    let apart = room.apart.iter().enumerate().map(|(n, path)| {
        let mount = look.mounts.at(&real.join(path)).filter(|_| n < APART);
        Below { path: folder.join(path), bytes: mount.and_then(|m| m.used(look)), apart: true }
    });
    let mut all: Vec<Below> = counted.chain(apart).collect();
    all.sort_by_key(|b| std::cmp::Reverse(b.bytes.unwrap_or_default()));
    let (mut n, mut bytes) = room.small;
    for rest in all.drain(MOST.min(all.len())..) {
        (n, bytes) = (n + 1, bytes.saturating_add(rest.bytes.unwrap_or_default()));
    }
    (all, (n, bytes))
}

impl Below {
    /// Enter looks into it.
    fn item(&self, world: &World) -> Item {
        let title = world.short(&self.path);
        let mut about = self.bytes.map_or("size not known".into(), size);
        if self.apart {
            about += ", a file system of its own and not counted above";
        }
        // What is shown must be the whole name. If signs in it can't be shown, it may look like another folder, so it can't be typed either.
        let action = match self.path.to_str().filter(|p| clean(p) == **p) {
            Some(_) => Action::Run(format!("storage {}", quoted(&title))),
            None => {
                about += ". Its name has signs that can't be shown. Enter copies it for a terminal";
                Action::Copy(escaped(&self.path))
            }
        };
        Item {
            id: format!("folder:{}", escaped(&self.path)),
            subtitle: about,
            icon: Icon::Builtin("file".into()),
            kind: Kind::Command,
            matched: vec![],
            score: 0,
            action,
            more: vec![],
            choice: Choice::Free,
            provider: String::new(),
            title,
        }
    }
}

fn notes(room: &Room, small: (usize, u64)) -> Vec<String> {
    let mut notes = vec![];
    if small.0 > 0 {
        notes.push(format!("{} with {} together", count(small.0, "smaller folder", "smaller folders"), size(small.1)));
    }
    if room.direct >= 1_000_000 {
        notes.push(format!("{} in files that are in no folder there", size(room.direct)));
    }
    if room.guessed {
        notes.push("There are very many files with several names, so these sums are only about right".into());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_missing_or_a_guess_is_told() {
        assert!(notes(&Room::default(), (0, 0)).is_empty());
        let room = Room { closed: 1, direct: 2_000_000, guessed: true, ..Room::default() };
        let notes = notes(&room, (2, 3000)).join("\n");
        for part in ["2 smaller folders with 3 kB", "2 MB in files that are in no folder", "only about right", "1 folder can't be read"] {
            assert!(notes.contains(part), "{part}: {notes}");
        }
    }
}
