//! Where shaders come from: the ones built in, and files the user puts into the `shaders` folders.
use crate::{Header, agsl, careful, rgba, why};
use launcher_core::{entry::clean, paths};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A shader as text, ready to compile.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    /// "koi", or the name of the file for one given by its path.
    pub name: String,
    pub text: String,
    /// Where it is, so that a change can be noticed.
    pub path: Option<PathBuf>,
    /// Comes with the launcher, and is tested. If its text begins with `#version`, the loops are left alone. Every other text gets the
    /// budget of `guard` into its loops.
    pub builtin: bool,
}

impl Source {
    /// In Android's language, which the renderer translates.
    pub fn is_agsl(&self) -> bool {
        self.path.as_deref().is_some_and(agsl::is_agsl)
    }

    /// If that goes wrong, the list has the other files anyway, and says so at this one.
    pub fn header(&self) -> Header {
        let read = || Ok(if self.is_agsl() { agsl::header(&self.text) } else { Header::parse(&self.text) });
        careful(read).unwrap_or_else(|e| Header { description: Some(e), ..Header::default() })
    }
}

/// A shader in the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// What the user types: "rain-valley".
    pub id: String,
    /// "Valley rain"
    pub title: String,
    pub header: Header,
    /// None for the ones built in.
    pub path: Option<PathBuf>,
}

macro_rules! builtin {
    ($($name:literal)*) => { &[$(($name, include_str!(concat!("../shaders/", $name, ".frag")))),*] };
}
pub const BUILTIN: &[(&str, &str)] = builtin! {
    "mountains" "pond" "koi" "dunes" "lanterns" "black-hole" "jellyfish" "earth" "rain-valley" "windows" "contour" "humpback" "rain" "photo"
};

/// What a monitor shows while its own wallpaper isn't ready, or when that doesn't work.
pub const INSTEAD: (&str, &str) = ("contour", include_str!("../shaders/contour.frag"));

/// The biggest shader file that is read. The largest in the gallery, `earth`, has 61 KB.
const MAX_FILE: u64 = 1 << 20;

/// Shaders in folders, on top of the built-in ones. A later folder wins when two have the same name.
#[derive(Clone, Debug)]
pub struct Gallery {
    pub folders: Vec<PathBuf>,
}

impl Default for Gallery {
    fn default() -> Gallery {
        Gallery { folders: vec![paths::data().join("shaders"), paths::config().join("shaders")] }
    }
}

impl Gallery {
    /// All shaders, by title.
    pub fn list(&self) -> Vec<Entry> {
        let mut out: Vec<Entry> = BUILTIN.iter().map(|b| entry(built_in(b))).collect();
        for file in self.files() {
            let Ok(text) = read(&file) else { continue };
            let Some(name) = name_of(&file).filter(|n| !n.is_empty()) else { continue };
            out.retain(|e| e.id != name);
            out.push(entry(Source { name, text, path: Some(file), builtin: false }));
        }
        out.sort_by_key(|e| e.title.to_lowercase());
        out
    }

    /// The user's own, by folder. The later ones count.
    pub(crate) fn files(&self) -> Vec<PathBuf> {
        let mut out = vec![];
        for folder in &self.folders {
            let mut files: Vec<PathBuf> =
                std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| is_shader(p)).collect();
            files.sort();
            out.append(&mut files);
        }
        out
    }

    /// Finds a shader by its name, as a path to a file, "color:#1d2021", or "photo:/path/to/picture.jpg".
    pub fn find(&self, spec: &str) -> Result<Source, String> {
        if let Some(hex) = spec.strip_prefix("color:") {
            let color = hex.strip_prefix('#').filter(|h| h.len() == 6).and_then(|h| u32::from_str_radix(h, 16).ok());
            let [r, g, b, _] = rgba(color.ok_or_else(|| format!("“{hex}” is not a colour like #1d2021"))?);
            let text = format!("void mainImage(out vec4 color, in vec2 p) {{ color = vec4({r:?}, {g:?}, {b:?}, 1.0); }}\n");
            return Ok(Source { name: spec.into(), text, path: None, builtin: true });
        }
        let id = if spec.starts_with("photo:") { "photo" } else { spec };
        if id.starts_with('/') {
            let path = PathBuf::from(id);
            let name = path.file_name().map_or(id.into(), |n| clean(&n.to_string_lossy()));
            return Ok(Source { name, text: read(&path)?, path: Some(path), builtin: false });
        }
        if let Some(path) = self.files().into_iter().rfind(|p| name_of(p).is_some_and(|n| n == id)) {
            return Ok(Source { name: id.into(), text: read(&path)?, path: Some(path), builtin: false });
        }
        if let Some((name, text)) = BUILTIN.iter().find(|(n, _)| *n == id) {
            return Ok(built_in(&(name, text)));
        }
        Err(format!("There is no shader called “{spec}”"))
    }

    /// Changes whenever a file is added, removed or saved.
    pub fn stamp(&self) -> Vec<(PathBuf, Option<SystemTime>)> {
        self.files().into_iter().map(|p| (p.clone(), std::fs::metadata(&p).and_then(|m| m.modified()).ok())).collect()
    }
}

fn built_in((name, text): &(&str, &str)) -> Source {
    Source { name: (*name).into(), text: (*text).into(), path: None, builtin: true }
}

fn entry(source: Source) -> Entry {
    let (id, header) = (source.name.as_str(), source.header());
    let title = header.name.clone().unwrap_or_else(|| {
        let words = id.replace(['-', '_'], " ");
        words.chars().take(1).flat_map(char::to_uppercase).chain(words.chars().skip(1)).collect()
    });
    Entry { id: id.into(), title, header, path: source.path }
}

/// What a file in a folder for shaders is called. It is shown in many places, also in a terminal.
fn name_of(file: &Path) -> Option<String> {
    file.file_stem().and_then(|s| s.to_str()).map(clean)
}

/// The only place that says which files are shaders.
pub fn is_shader(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "frag" || e == "glsl") || agsl::is_agsl(path)
}

fn read(path: &Path) -> Result<String, String> {
    let fail = |why: String| format!("Can't read {}: {why}", path.display());
    paths::read(path, MAX_FILE).map_err(|e| match e.kind() {
        ErrorKind::Other => fail("it isn't a text file of less than 1 MB".into()),
        _ => fail(why(&e)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_shaders_are_complete() {
        for (name, text) in BUILTIN {
            let h = Header::parse(text);
            assert_eq!(h.problems, vec![], "{name}");
            assert!(h.name.is_some() && h.description.is_some(), "{name}");
            if h.license.as_deref() == Some("MIT") {
                assert!(
                    text.contains("Permission is hereby granted") && text.contains("Copyright (c) 2026"),
                    "{name} has lost its licence"
                );
                assert!(h.author.is_some(), "{name}");
            } else {
                assert_eq!(h.license.as_deref(), Some("GPL-3.0-or-later"), "{name}");
            }
            for p in &h.params {
                assert!(!text.contains("#version") || text.contains(&format!("uniform float {};", p.id)), "{name}: {}", p.id);
            }
        }
    }

    #[test]
    fn finds_and_overrides() {
        let dir = std::env::temp_dir().join(format!("gallery-{}", std::process::id()));
        let g = Gallery { folders: vec![dir.join("a"), dir.join("b"), dir.join("missing")] };
        g.folders[..2].iter().for_each(|f| std::fs::create_dir_all(f).unwrap());
        std::fs::write(dir.join("a/my_sky.glsl"), "one").unwrap();
        std::fs::write(dir.join("b/koi.frag"), "// @name Mine\n").unwrap();
        std::fs::write(dir.join("b/notes.txt"), "").unwrap();
        std::fs::write(dir.join("b/pond.agsl"), "// @param big 0..10 = 5 Size @follow battery\n").unwrap();
        std::fs::write(dir.join("b/binary.frag"), [0xff, 0xfe]).unwrap();
        std::fs::write(dir.join("b/odd.agsl"), agsl::MISTAKE).unwrap();
        std::fs::write(dir.join("a/s\u{1b}[31mea.frag"), "red").unwrap();
        rustix::fs::mkfifoat(rustix::fs::CWD, dir.join("b/pipe.frag"), rustix::fs::Mode::RUSR).unwrap();
        let list = g.list();
        assert_eq!(list.len(), BUILTIN.len() + 3);
        // The name as it is shown is the one to find it by.
        assert!(list.iter().any(|e| e.id == "s[31mea" && !e.title.contains('\u{1b}')));
        assert_eq!(g.find("s[31mea").unwrap().text, "red");
        let pipe = dir.join("b/pipe.frag");
        assert!(g.find("pipe").unwrap_err().ends_with("it isn't a text file of less than 1 MB") && g.find(pipe.to_str().unwrap()).is_err());
        // One that our own code can't handle is there with the reason, and the others as always.
        assert!(list.iter().find(|e| e.id == "odd").unwrap().header.description.as_ref().unwrap().contains("made a mistake"));
        assert_eq!(list.iter().find(|e| e.id == "my_sky").unwrap().title, "My sky");
        assert_eq!(list.iter().find(|e| e.id == "koi").unwrap().title, "Mine");
        assert!(!g.find("koi").unwrap().builtin && g.find("rain").unwrap().builtin);
        // The settings of an Android shader say something else in the same words.
        let pond = g.find("pond").unwrap();
        assert!(pond.is_agsl() && !pond.builtin && pond.header() == list.iter().find(|e| e.id == "pond").unwrap().header);
        assert_eq!(pond.header().params[0].follow, crate::Follow::read("battery * 0.1"));
        let before = g.stamp();
        std::fs::write(dir.join("a/new.frag"), "").unwrap();
        assert_ne!(before, g.stamp());
        for bad in ["nothing", "color:#12", "color:#é1234", "/nowhere.frag", "", "../koi", dir.to_str().unwrap()] {
            assert!(g.find(bad).is_err(), "{bad}");
        }
        assert!(g.find("color:#ff0000").unwrap().text.contains("vec4(1.0, 0.0, 0.0, 1.0)"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
