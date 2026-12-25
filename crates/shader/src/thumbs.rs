//! Small pictures of the shaders for lists. Those of the launcher's own shaders are part of the program, so they are there at once. The
//! others are drawn once by the wallpaper program and kept in the cache folder. Everyone else only looks for them.
use crate::gallery::BUILTIN;
use crate::{Gallery, Header, Look, Order, Source, Studio, client, photo, why};
use image::{DynamicImage, RgbaImage, codecs::jpeg::JpegEncoder, imageops::FilterType};
use launcher_core::{paths, theme::Theme};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// What a tile needs on a screen with a scale of 200%.
pub const SIZE: (u32, u32) = (320, 200);
const QUALITY: u8 = 82;
const MADE: &str = "made ";
/// Pictures of deleted shaders and other themes go after this time, and the oldest ones when all together are bigger than this.
const OLD: Duration = Duration::from_secs(60 * 86400);
const MOST: u64 = 16 << 20;
/// More than any small picture has.
const MAX_FILE: u64 = 1 << 20;

macro_rules! ready {
    ($($name:literal)*) => { &[$(($name, include_bytes!(concat!("../shaders/small/", $name, ".jpg")))),*] };
}
/// `launcher-wallpaper thumbs --ready crates/shader/shaders/small` makes them again.
const READY: &[(&str, &[u8])] = ready! {
    "mountains" "pond" "koi" "dunes" "lanterns" "black-hole" "jellyfish" "earth" "rain-valley" "windows" "contour" "humpback" "rain"
};
/// The name of each and the checksum of the shader it shows.
const MADE_FROM: &str = include_str!("../shaders/small/made-from");

/// The small picture of one shader or photo.
#[derive(Clone, Debug, PartialEq)]
pub struct Small {
    /// Is part of this program.
    ready: Option<&'static [u8]>,
    /// Where it is as a file, once it is made. Another text, theme or photo is another file.
    pub path: PathBuf,
}

impl Small {
    fn new(name: &str, sum: u64, ready: Option<&'static [u8]>) -> Small {
        Small { ready, path: folder().join(format!("{name}-{sum:016x}.jpg")) }
    }

    fn of(source: &Source, look: &Look) -> Small {
        let ready = READY.iter().find(|r| source.builtin && r.0 == source.name).map(|r| r.1);
        let drawn_as = if ready.is_some() { String::new() } else { format!("{} {SIZE:?} {look:?}", env!("CARGO_PKG_VERSION")) };
        // A name can be a colour, "color:#1d2021", or a file of the user's with anything in it.
        let name: String = source.name.chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).take(60).collect();
        Small::new(&name, checksum(drawn_as.bytes().chain(source.text.bytes())), ready)
    }

    /// Of what `Gallery::find` understands.
    pub fn find(gallery: &Gallery, spec: &str, look: &Look) -> Option<Small> {
        match spec.strip_prefix("photo:") {
            Some(file) => Small::of_photo(Path::new(file)),
            None => gallery.find(spec).ok().map(|s| Small::of(&s, look)),
        }
    }

    /// Known by its time and size. To read 30 MB each time, only to know a photo again, would take too long.
    pub fn of_photo(file: &Path) -> Option<Small> {
        let info = std::fs::metadata(file).ok()?;
        Some(Small::new("photo", checksum(format!("{SIZE:?} {file:?} {} {:?}", info.len(), info.modified().ok()).bytes()), None))
    }

    /// Whether it is part of the program, so nobody has to draw it.
    pub fn is_builtin(&self) -> bool {
        self.ready.is_some()
    }

    /// A JPEG file, if it is made.
    pub fn read(&self) -> Option<Vec<u8>> {
        let small = || std::fs::metadata(&self.path).is_ok_and(|m| m.len() < MAX_FILE);
        self.ready.map(<[u8]>::to_vec).or_else(|| small().then(|| std::fs::read(&self.path).ok()).flatten())
    }

    /// Puts a ready one where others can find it as a file. A list shows it as an icon, and an icon is a file.
    pub fn keep(&self) {
        if let Some(bytes) = self.ready.filter(|_| !self.path.exists()) {
            // Without it the list has another icon.
            let _ = std::fs::create_dir_all(folder()).map_err(|e| e.to_string()).and_then(|()| write(&self.path, bytes));
        }
    }
}

fn folder() -> PathBuf {
    paths::cache().join("shaders")
}

/// The same in every version of the launcher, on every computer.
pub(crate) fn checksum(bytes: impl Iterator<Item = u8>) -> u64 {
    bytes.fold(0xcbf2_9ce4_8422_2325, |sum, b| (sum ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

/// The picture to begin with, until the shader itself is there: red, green, blue, alpha, the top row first, cut to fill `size`.
pub fn pixels(shader: &Source, look: &Look, size: (u32, u32)) -> Option<Vec<u8>> {
    let small = Small::of(shader, look);
    // The ready ones are dark. In a light theme that would be a flash of night.
    if small.is_builtin() && look.dark < 0.5 {
        return None;
    }
    let picture = image::load_from_memory(&small.read()?).ok()?;
    Some(picture.resize_to_fill(size.0, size.1, FilterType::Triangle).into_rgba8().into_raw())
}

/// All shaders of the gallery and `also` others, such as "photo:/path/to/picture.jpg", whose picture isn't part of the program.
fn drawn(gallery: &Gallery, look: &Look, also: &[String]) -> Vec<(String, Small)> {
    let mut all: Vec<(String, Small)> = vec![];
    let list = gallery.list().into_iter().filter(|e| e.header.draws_alone()).map(|e| e.id);
    for spec in list.chain(also.iter().cloned()) {
        if let Some(small) = Small::find(gallery, &spec, look).filter(|s| !s.is_builtin() && !all.iter().any(|a| a.1 == *s)) {
            all.push((spec, small));
        }
    }
    all
}

/// Makes the missing ones in another process, and waits for it. `made` is called after each.
pub fn request(gallery: &Gallery, theme: &Theme, also: &[String], mut made: impl FnMut()) -> Result<(), String> {
    if drawn(gallery, &Look::from(theme), also).iter().all(|(_, s)| s.path.exists()) {
        return Ok(());
    }
    let theme = serde_json::to_string(theme).map_err(|e| e.to_string())?;
    let mut command = Command::new(client::program());
    command.args(["thumbs", "--theme", &theme]).args(also.iter().flat_map(|a| ["--also", a]));
    let child = command.stdin(Stdio::null()).stdout(Stdio::piped()).spawn();
    let mut child = child.map_err(|e| format!("Can't start {}: {}", client::program().display(), why(&e)))?;
    BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok).filter(|l| l.starts_with(MADE)).for_each(|_| made());
    match child.wait() {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("Making small pictures of the shaders failed: {s}")),
        Err(e) => Err(e.to_string()),
    }
}

/// What the other process does, with a line on standard output after each picture. One broken shader doesn't keep the others from their picture.
pub fn make(gallery: &Gallery, look: &Look, also: &[String]) -> Result<Vec<String>, String> {
    let (folder, all) = (folder(), drawn(gallery, look, also));
    std::fs::create_dir_all(&folder).map_err(|e| format!("Can't make {}: {}", folder.display(), why(&e)))?;
    let mut problems = vec![];
    let missing: Vec<_> = all.iter().filter(|(_, s)| !s.path.exists()).collect();
    if !missing.is_empty() {
        let studio = Studio::new()?;
        for (shader, small) in missing {
            match draw(&studio, gallery, shader, look).and_then(|jpeg| write(&small.path, &jpeg)) {
                // Whoever asked may be gone.
                Ok(()) => drop(writeln!(std::io::stdout(), "{MADE}{}", small.path.display())),
                Err(e) => problems.push(e),
            }
        }
    }
    tidy(&folder, |file| all.iter().any(|(_, s)| s.path == file), MOST);
    Ok(problems)
}

/// Removes old files, and then the oldest until the rest needs no more than `most`. Those that are in use stay.
fn tidy(folder: &Path, used: impl Fn(&Path) -> bool, most: u64) {
    let info = |f: std::fs::DirEntry| f.metadata().ok().filter(|m| m.is_file()).and_then(|m| Some((m.modified().ok()?, m.len(), f.path())));
    let mut files: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().filter_map(info).collect();
    files.sort();
    let mut sum: u64 = files.iter().map(|f| f.1).sum();
    for (made, size, path) in files {
        if (sum > most || made.elapsed().is_ok_and(|age| age > OLD)) && !used(&path) && std::fs::remove_file(&path).is_ok() {
            sum -= size;
        }
    }
}

/// Draws the ones that are part of the program, where their shader has changed. For whoever changes a shader.
pub fn make_ready(folder: &Path) -> Result<(), String> {
    let (gallery, look, studio) = (Gallery { folders: vec![] }, Look::from(&Theme::default()), Studio::new()?);
    let mut list = String::new();
    for (name, text) in BUILTIN.iter().filter(|(_, text)| !Header::parse(text).needs_photo) {
        let (file, line) = (folder.join(format!("{name}.jpg")), made_from(name, text));
        if !file.exists() || !MADE_FROM.contains(&line) {
            write(&file, &draw(&studio, &gallery, name, &look)?)?;
        }
        list += &line;
    }
    write(&folder.join("made-from"), list.as_bytes())
}

fn made_from(name: &str, text: &str) -> String {
    format!("{name} {:016x}\n", checksum(text.bytes()))
}

/// With its own settings, at the moment it names itself.
fn draw(studio: &Studio, gallery: &Gallery, shader: &str, look: &Look) -> Result<Vec<u8>, String> {
    // Drawn twice as large, so that thin lines come out smooth. Those of the map are one pixel wide at any size: they would lose their colour.
    let times = if shader == "contour" { 1 } else { 2 };
    let (r, size) = (&studio.renderer, (times * SIZE.0, times * SIZE.1));
    // Scenes that follow the clock look their best at night in a dark theme.
    let hour = Some(if look.dark > 0.5 { 21.0 } else { 10.0 });
    let order = Order {
        shader: shader.into(),
        size,
        params: BTreeMap::new(),
        values: BTreeMap::new(),
        photo: None,
        look: look.clone(),
        at: None,
        hour,
        transparent: false,
    };
    let (compiled, mut pixels) = (r.compile(&gallery.find(shader)?)?, vec![]);
    let result = photo::load_for(r, &compiled, photo::chosen(shader, None).as_deref(), 0).and_then(|photo| {
        let result = studio.draw(&order, &compiled, photo.as_ref(), |mut rows| {
            pixels.append(&mut rows);
            Ok(())
        });
        photo.into_iter().for_each(|p| r.delete_photo(p));
        result
    });
    r.delete(compiled);
    result?;
    let picture = RgbaImage::from_raw(size.0, size.1, pixels).ok_or("The picture isn't complete")?;
    let small = DynamicImage::from(picture).resize_exact(SIZE.0, SIZE.1, FilterType::Lanczos3).into_rgb8();
    let mut jpeg = vec![];
    JpegEncoder::new_with_quality(&mut jpeg, QUALITY).encode_image(&small).map_err(|e| e.to_string())?;
    Ok(jpeg)
}

/// The file appears only when it is complete.
fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let part = path.with_extension(format!("{}.part", std::process::id()));
    let done = std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, path));
    done.map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("Can't write {}: {}", path.display(), why(&e))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shader_has_a_picture_of_what_it_is_now() {
        for (name, text) in BUILTIN.iter().filter(|(_, text)| !Header::parse(text).needs_photo) {
            let new = "make its small picture again: launcher-wallpaper thumbs --ready crates/shader/shaders/small";
            assert!(MADE_FROM.contains(&made_from(name, text)), "{name} has changed, {new}");
            let ready = READY.iter().find(|r| r.0 == *name).unwrap_or_else(|| panic!("{name} is new, {new}, and add it to READY"));
            let picture = image::load_from_memory_with_format(ready.1, image::ImageFormat::Jpeg).unwrap();
            assert_eq!((picture.width(), picture.height()), SIZE, "{name}");
            assert!(ready.1.len() < 20_000, "{name} has {} bytes", ready.1.len());
        }
        assert_eq!(MADE_FROM.lines().count(), READY.len());
    }

    #[test]
    fn a_shader_of_the_user_with_the_same_name_has_its_own() {
        let look = Look::from(&Theme::default());
        let koi = Gallery { folders: vec![] }.find("koi").unwrap();
        let theirs = Source { path: Some("/x/koi.frag".into()), builtin: false, ..koi.clone() };
        let (a, b) = (Small::of(&koi, &look), Small::of(&theirs, &look));
        assert!(a.is_builtin() && !b.is_builtin() && a.path != b.path);
        assert_ne!(b.path, Small::of(&Source { text: koi.text.clone() + " ", ..theirs.clone() }, &look).path);
        let light = Look { dark: 0.0, ..look.clone() };
        assert_ne!(b.path, Small::of(&theirs, &light).path);
        assert_eq!(a.path, Small::of(&koi, &light).path);
        assert_eq!(pixels(&koi, &look, (32, 20)).unwrap().len(), 32 * 20 * 4);
        assert!(pixels(&koi, &light, (32, 20)).is_none() && pixels(&theirs, &look, (32, 20)).is_none());
        // Whatever the name has in it, the file is in the folder.
        assert_eq!(Small::of(&Source { name: "../../a b".into(), ..theirs }, &look).path.parent(), a.path.parent());
    }

    #[test]
    fn the_folder_has_a_limit() {
        let dir = std::env::temp_dir().join(format!("tidy-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        for (name, days) in [("a", 90), ("used", 80), ("b", 3), ("c", 2), ("d", 1)] {
            std::fs::write(dir.join(name), [0; 100]).unwrap();
            let time = std::time::SystemTime::now() - Duration::from_secs(days * 86400);
            std::fs::File::options().write(true).open(dir.join(name)).unwrap().set_modified(time).unwrap();
        }
        let left = |most| {
            tidy(&dir, |f| f.ends_with("used"), most);
            let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names.join(" ")
        };
        assert_eq!(left(1000), "b c d folder used");
        assert_eq!(left(250), "d folder used");
        assert_eq!(left(0), "folder used");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
