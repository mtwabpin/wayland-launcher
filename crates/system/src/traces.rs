//! What an app has kept in the home folder. No list says which folders belong to which app, so only those count that are called like it.
use crate::folders;
use crate::look::Look;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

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
    /// False: it is more than that. There wasn't enough time, a folder is closed, or something else is mounted in there.
    pub whole: bool,
}

/// `names` in any case.
pub fn find(look: &Look, names: &[String]) -> Vec<PathBuf> {
    let world = look.world;
    let names: Vec<String> = names.iter().map(|n| n.to_lowercase()).filter(|n| n.len() > 1 && !COMMON.contains(&n.as_str())).collect();
    let mut found = vec![];
    for (base, hidden) in [(&world.config, false), (&world.data, false), (&world.state, false), (&world.cache, false), (&world.home, true)]
    {
        for (name, path) in below(look, base, &names) {
            let Some(name) = (if hidden { name.strip_prefix('.') } else { Some(name.as_str()) }) else { continue };
            // "~/.config" isn't the folder of an app called "Config".
            if [&world.config, &world.data, &world.state, &world.cache].iter().any(|b| b.starts_with(&path)) {
                continue;
            }
            if names.iter().any(|n| n == name) {
                found.push(path);
            } else if MAKERS.contains(&name) {
                found.extend(below(look, &path, &names).into_iter().filter(|(name, _)| names.contains(name)).map(|(_, path)| path));
            }
        }
    }
    found.truncate(MOST);
    found
}

/// The folders in it that are called like one of these or like a maker, by their names in small letters. No links: what they lead to isn't there.
fn below(look: &Look, folder: &Path, names: &[String]) -> Vec<(String, PathBuf)> {
    let Some(real) = look.real(folder) else { return vec![] };
    let names: HashSet<String> = names.iter().cloned().chain(MAKERS.map(String::from)).collect();
    let names = look.at(&real.clone(), move |pulse| {
        let all = fs::read_dir(real).into_iter().flatten().flatten().take_while(|_| pulse.beat());
        let all = all.map(|e| (e.file_name().to_string_lossy().to_lowercase(), e));
        let all = all.filter(|(name, _)| names.contains(name) || name.strip_prefix('.').is_some_and(|n| names.contains(n)));
        all.filter(|(_, e)| e.file_type().is_ok_and(|t| t.is_dir())).map(|(name, e)| (name, e.file_name())).take(1000).collect::<Vec<_>>()
    });
    let mut all: Vec<_> = names.into_iter().flatten().map(|(name, real)| (name, folder.join(real))).collect();
    all.sort();
    all
}

/// None: it isn't there, or it doesn't answer.
pub fn measure(look: &Look, folder: PathBuf) -> Option<Trace> {
    let real = look.real(&folder)?;
    let (mounted, top) = (look.mounts.below(&real), real.clone());
    let room = look.briefly(&real, PATIENCE, move |pulse| folders::room(&top, &mounted, pulse))?.ok()?;
    Some(Trace { folder, bytes: room.bytes, whole: room.whole && room.apart.is_empty() && room.closed == 0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, output};

    /// What is on another disk isn't counted, and a folder that nobody may look into isn't either. Then there is more than the number says.
    #[test]
    fn more_than_can_be_counted() {
        use std::os::unix::fs::PermissionsExt;
        let t = Folder::new("traces-more");
        t.file("home/me/.config/web/x", "x");
        t.file("home/me/.config/web/disk/x", "x");
        t.file("home/me/.config/web/shut/x", "x");
        let whole = |mounts: &str| {
            t.file("proc/self/mountinfo", mounts);
            let (world, out) = (std::sync::Arc::new(t.world()), output());
            measure(&Look::new(&world, &out), t.path("home/me/.config/web")).unwrap().whole
        };
        let root = format!("1 0 8:1 / {} rw - ext4 /dev/sda1 rw\n", t.path("").display()).replace("/ rw", " rw");
        assert!(whole(&root));
        assert!(!whole(&format!("{root}2 1 8:2 / {} rw - ext4 /dev/sdb1 rw\n", t.path("home/me/.config/web/disk").display())));
        let shut = |mode| std::fs::set_permissions(t.path("home/me/.config/web/shut"), std::fs::Permissions::from_mode(mode)).unwrap();
        shut(0o000);
        // Nothing is closed for root.
        assert!(!whole(&root) || std::fs::read_dir(t.path("home/me/.config/web/shut")).is_ok());
        shut(0o700);
    }

    #[test]
    fn folders_with_its_name() {
        let t = Folder::new("traces");
        let (world, out) = (std::sync::Arc::new(t.world()), output());
        let look = Look::new(&world, &out);
        for file in [
            ".config/Web/x", ".config/webby/x", ".cache/mozilla/web/x", ".cache/other/web/x", ".web/x", ".local/share/org.example.Web/x",
            "web/x", ".local/state/app/x",
        ] {
            t.file(&format!("home/me/{file}"), "x");
        }
        t.link("home/me/web", "home/me/.local/share/web");
        let names = ["web", "Org.Example.web", "app", "config", "local", "", "x"].map(String::from);
        let found: Vec<String> = find(&look, &names).iter().map(|p| world.short(p)).collect();
        assert_eq!(found, ["~/.config/Web", "~/.local/share/org.example.Web", "~/.cache/mozilla/web", "~/.web"]);
        let size = measure(&look, t.path("home/me/.config/Web")).unwrap();
        assert!(size.whole && size.bytes > 0 && measure(&look, t.path("home/me/none")).is_none());
    }
}
