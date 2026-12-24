//! Small pictures of the shaders for lists, kept in the cache folder. The wallpaper program makes them, everyone else only looks for them.
use crate::{Gallery, Look, Order, Source, Studio, client, why};
use image::imageops::FilterType;
use launcher_core::{paths, theme::Theme};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

pub const SIZE: (u32, u32) = (480, 270);
const MADE: &str = "made ";
/// Pictures of deleted shaders and other themes go after this time.
const OLD: Duration = Duration::from_secs(60 * 86400);

fn folder() -> PathBuf {
    paths::cache().join("shaders")
}

/// Where the picture of this shader in this theme is, once it is made. Another text or theme is another file.
pub fn path(shader: &Source, look: &Look) -> PathBuf {
    let mut h = DefaultHasher::new();
    (env!("CARGO_PKG_VERSION"), &shader.text, SIZE).hash(&mut h);
    look.colors.iter().flatten().chain([&look.dark]).for_each(|v| v.to_bits().hash(&mut h));
    folder().join(format!("{}-{:016x}.png", shader.name, h.finish()))
}

/// The picture, if it is made, cut to fill `size`: red, green, blue, alpha, the top row first.
pub fn pixels(shader: &Source, look: &Look, size: (u32, u32)) -> Option<Vec<u8>> {
    let picture = image::open(path(shader, look)).ok()?;
    Some(picture.resize_to_fill(size.0, size.1, FilterType::Triangle).into_rgba8().into_raw())
}

/// Those that still have to be made. A shader that needs a photo has none.
fn missing(gallery: &Gallery, look: &Look) -> Vec<(String, PathBuf)> {
    let list = gallery.list().into_iter().filter(|e| !e.header.needs_photo);
    list.filter_map(|e| Some((path(&gallery.find(&e.id).ok()?, look), e.id))).filter(|(p, _)| !p.exists()).map(|(p, id)| (id, p)).collect()
}

/// Makes the missing ones in another process, and waits for it. That takes a few seconds the first time, so `made` is called after each.
pub fn request(gallery: &Gallery, theme: &Theme, mut made: impl FnMut()) -> Result<(), String> {
    if missing(gallery, &Look::from(theme)).is_empty() {
        return Ok(());
    }
    let theme = serde_json::to_string(theme).map_err(|e| e.to_string())?;
    let mut command = Command::new(client::program());
    let child = command.args(["thumbs", "--theme", &theme]).stdin(Stdio::null()).stdout(Stdio::piped()).spawn();
    let mut child = child.map_err(|e| format!("Can't start {}: {}", client::program().display(), why(&e)))?;
    BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok).filter(|l| l.starts_with(MADE)).for_each(|_| made());
    match child.wait() {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("Making small pictures of the shaders failed: {s}")),
        Err(e) => Err(e.to_string()),
    }
}

/// What the other process does, with a line on standard output after each picture. One broken shader doesn't keep the others from their picture.
pub fn make(gallery: &Gallery, look: &Look) -> Result<Vec<String>, String> {
    let (folder, missing) = (folder(), missing(gallery, look));
    std::fs::create_dir_all(&folder).map_err(|e| format!("Can't make {}: {}", folder.display(), why(&e)))?;
    let old = |f: &std::fs::DirEntry| f.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age > OLD));
    for file in std::fs::read_dir(&folder).into_iter().flatten().flatten().filter(old) {
        let _ = std::fs::remove_file(file.path());
    }
    if missing.is_empty() {
        return Ok(vec![]);
    }
    let studio = Studio::new()?;
    let mut problems = vec![];
    for (shader, path) in missing {
        // Scenes that follow the clock look their best at night in a dark theme.
        let hour = Some(if look.dark > 0.5 { 21.0 } else { 10.0 });
        let order = Order {
            shader, size: SIZE, params: BTreeMap::new(), values: BTreeMap::new(), photo: None, look: look.clone(), at: None, hour, transparent: false,
        };
        match studio.export(gallery, &order, &path) {
            // Whoever asked may be gone.
            Ok(()) => drop(writeln!(std::io::stdout(), "{MADE}{}", path.display())),
            Err(e) => problems.push(e),
        }
    }
    Ok(problems)
}
