//! What an app has kept in the home folder. No list says which folders belong to which app, so only those count that are called like it.
use crate::folders;
use crate::world::World;
use launcher_core::Output;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Makers that have a folder for all their apps.
const MAKERS: [&str; 5] = ["mozilla", "bravesoftware", "google", "microsoft", "jetbrains"];
/// A folder with this name can belong to anybody.
const COMMON: [&str; 10] = ["app", "apps", "desktop", "client", "main", "launcher", "electron", "java", "python", "cache"];
/// A very large folder doesn't hold up the others.
const PATIENCE: Duration = Duration::from_secs(10);
const MOST: usize = 12;

pub struct Trace {
    pub folder: PathBuf,
    pub bytes: u64,
    /// False: there wasn't enough time, it is more than that.
    pub whole: bool,
}

/// `names` in any case.
pub fn find(world: &World, names: &[String]) -> Vec<PathBuf> {
    let names: Vec<String> = names.iter().map(|n| n.to_lowercase()).filter(|n| n.len() > 1 && !COMMON.contains(&n.as_str())).collect();
    let mut found = vec![];
    for (base, hidden) in [(&world.config, false), (&world.data, false), (&world.state, false), (&world.cache, false), (&world.home, true)]
    {
        for (name, path) in below(base) {
            let Some(name) = (if hidden { name.strip_prefix('.') } else { Some(name.as_str()) }) else { continue };
            // "~/.config" isn't the folder of an app called "Config".
            if [&world.config, &world.data, &world.state, &world.cache].iter().any(|b| b.starts_with(&path)) {
                continue;
            }
            if names.iter().any(|n| n == name) {
                found.push(path);
            } else if MAKERS.contains(&name) {
                found.extend(below(&path).into_iter().filter(|(name, _)| names.contains(name)).map(|(_, path)| path));
            }
        }
    }
    found.truncate(MOST);
    found
}

/// The folders in it, by their names in small letters. No links: what they lead to isn't there.
fn below(folder: &Path) -> Vec<(String, PathBuf)> {
    let all = fs::read_dir(folder).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()));
    let mut all: Vec<_> = all.map(|e| (e.file_name().to_string_lossy().to_lowercase(), e.path())).collect();
    all.sort();
    all
}

pub fn measure(folder: PathBuf, out: &Output) -> Option<Trace> {
    let start = Instant::now();
    let room = folders::room_quietly(&folder, &mut |_, _| !out.stopped() && start.elapsed() < PATIENCE).ok()?;
    (!out.stopped()).then_some(Trace { folder, bytes: room.bytes, whole: room.whole })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, output};

    #[test]
    fn folders_with_its_name() {
        let t = Folder::new("traces");
        let world = t.world();
        for file in [
            ".config/Web/x", ".config/webby/x", ".cache/mozilla/web/x", ".cache/other/web/x", ".web/x", ".local/share/org.example.Web/x",
            "web/x", ".local/state/app/x",
        ] {
            t.file(&format!("home/me/{file}"), "x");
        }
        t.link("home/me/web", "home/me/.local/share/web");
        let names = ["web", "Org.Example.web", "app", "config", "local", "", "x"].map(String::from);
        let found: Vec<String> = find(&world, &names).iter().map(|p| world.short(p)).collect();
        assert_eq!(found, ["~/.config/Web", "~/.local/share/org.example.Web", "~/.cache/mozilla/web", "~/.web"]);
        let size = measure(t.path("home/me/.config/Web"), &output()).unwrap();
        assert!(size.whole && size.bytes > 0);
    }
}
