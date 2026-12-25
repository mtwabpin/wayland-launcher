//! Wallpapers in a backup: which one is on, and the shaders that the user has added. Pictures stay out, since they may be large and are the user's
//! own files: only where they are is written down.
use super::{Shared, full};
use crate::gallery::{BUILTIN, Gallery, is_shader};
use crate::{Choice, Follow, Saved, client};
use launcher_core::entry::clean;
use launcher_core::{Found, paths, saved};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FILE: &str = "wallpaper.json";
const SHADERS: &str = "shaders";
const LARGEST: u64 = 1 << 20;
/// Shaders, and monitors.
const MANY: usize = 1000;
/// The ids of the pieces.
const FILES: &str = "files";
const CHOICE: &str = "choice";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    all: Option<Choice>,
    monitors: BTreeMap<String, Choice>,
    still: bool,
}

impl Kept {
    fn of(saved: &Saved) -> Kept {
        Kept { all: saved.all.clone(), monitors: saved.monitors.clone(), still: saved.still }
    }
    fn choices(&self) -> impl Iterator<Item = &Choice> {
        self.all.iter().chain(self.monitors.values())
    }
    fn text(&self) -> String {
        let name = |c: &Choice| if c.off() { "none".into() } else { c.shader.clone() };
        let all = self.all.iter().map(name);
        all.chain(self.monitors.iter().map(|(m, c)| format!("{} on {m}", name(c)))).collect::<Vec<_>>().join(", ")
    }
}

/// What a folder of a backup has that isn't here.
struct Plan {
    /// Names and texts.
    files: Vec<(String, Vec<u8>)>,
    choice: Option<Kept>,
    /// One of the shaders in `choice` isn't from the launcher.
    foreign: bool,
    bad: Vec<String>,
}

/// The files of shaders in a folder. An error for what is no shader: nobody but `save` puts something there.
fn shaders(folder: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let entries = match folder.read_dir() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        entries => entries.map_err(|e| e.to_string())?,
    };
    let mut all = vec![];
    for entry in entries.take(MANY + 1).flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(['.', '-']) || name.len() > 100 || clean(&name) != name || !is_shader(Path::new(&name)) {
            return Err(format!("“{}” isn't the name of a shader", clean(&name).chars().take(60).collect::<String>()));
        }
        let text = saved::read(&entry.path(), LARGEST)?;
        if std::str::from_utf8(&text).is_err() {
            return Err(format!("{name} isn't a text"));
        }
        all.push((name, text));
    }
    all.sort();
    if all.len() > MANY { Err("there are more shaders than anybody has".into()) } else { Ok(all) }
}

/// Is this a wallpaper that can be shown? The answer says whether it comes with the launcher.
fn known(choice: &Choice, gallery: &Gallery) -> Result<bool, String> {
    let shader = &choice.shader;
    let numbers = choice.params.len() <= 200 && choice.params.values().all(|v| v.is_finite());
    // Values only arrive, so a setting that follows one switches nothing on. An empty text means that it follows nothing.
    let follows = choice.follow.len() <= 200 && choice.follow.values().all(|f| f.is_empty() || Follow::read(f).is_some());
    if clean(shader) != *shader || shader.len() > 4000 || !numbers || !follows {
        return Err("something in it makes no sense".into());
    }
    if choice.off() {
        return Ok(true);
    }
    if shader.starts_with('/') && !is_shader(Path::new(shader)) {
        return Err("it isn't a shader".into());
    }
    let picture = shader.strip_prefix("photo:").map(full).or_else(|| choice.photo.clone());
    if let Some(p) = picture.filter(|p| !p.is_absolute() || !p.is_file()) {
        return Err(format!("the picture {} isn't here", clean(&paths::short(&p))));
    }
    gallery.find(shader).map(|s| s.builtin)
}

impl Shared {
    pub(super) fn save_in(&self, folder: &Path) -> Result<Option<String>, String> {
        let file = self.file();
        let mut out = vec![];
        if file.exists() {
            let text = std::fs::read(&file).map_err(|e| format!("{}: {e}", paths::short(&file)))?;
            let saved: Saved = serde_json::from_slice(&text).map_err(|e| format!("{}: {e}", paths::short(&file)))?;
            let kept = Kept::of(&saved);
            for c in kept.choices() {
                if c.shader.starts_with('/') {
                    out.push(format!("the shader {}, because it isn't in the folder for shaders", paths::short(Path::new(&c.shader))));
                }
                if c.photo.is_some() || c.shader.starts_with("photo:") {
                    out.push("the picture of your wallpaper, only where it is".to_string());
                }
            }
            saved::write(&folder.join(FILE), &serde_json::to_vec_pretty(&kept).map_err(|e| e.to_string())?)?;
        }
        // Those in a later folder count, so they come last.
        let all: BTreeMap<String, PathBuf> =
            self.gallery.files().into_iter().filter_map(|f| Some((f.file_name()?.to_str()?.to_string(), f))).collect();
        if !all.is_empty() {
            std::fs::create_dir(folder.join(SHADERS)).map_err(|e| e.to_string())?;
        }
        for (name, path) in all {
            // What a link leads to counts here, too.
            let text = path.canonicalize().map_err(|e| e.to_string()).and_then(|real| saved::read(&real, LARGEST));
            match text {
                Ok(text)
                    if std::str::from_utf8(&text).is_ok() && !name.starts_with(['.', '-']) && name.len() <= 100 && clean(&name) == name =>
                {
                    saved::write(&folder.join(SHADERS).join(name), &text)?
                }
                // It doesn't work here either.
                _ => out.push(format!("{}, because it isn't a shader that can be read", clean(&name))),
            }
        }
        out.dedup();
        Ok((!out.is_empty()).then(|| out.join(". ")))
    }

    fn plan(&self, folder: &Path) -> Result<Plan, String> {
        let mut plan = Plan { files: vec![], choice: None, foreign: false, bad: vec![] };
        let here = self.gallery.files();
        for (name, text) in shaders(&folder.join(SHADERS))? {
            let stem = |p: &Path| p.file_stem().map(|s| s.to_os_string());
            // The last one counts.
            match here.iter().rfind(|p| stem(p) == stem(Path::new(&name))) {
                Some(p) if std::fs::read(p).is_ok_and(|old| old == text) => {}
                Some(p) if p.parent() != self.gallery.folders.first().map(PathBuf::as_path) || !p.ends_with(&name) || p.is_symlink() => {
                    plan.bad.push(format!("{name}, because {} would be in its way", paths::short(p)))
                }
                _ => plan.files.push((name, text)),
            }
        }
        let file = folder.join(FILE);
        if file.symlink_metadata().is_err() {
            return Ok(plan);
        }
        let mut kept: Kept =
            serde_json::from_slice(&saved::read(&file, LARGEST)?).map_err(|e| format!("{FILE} can't be read: {}", saved::short(&e)))?;
        if kept.monitors.len() > MANY {
            return Err("there are more monitors than anybody has".into());
        }
        let with = Gallery { folders: [&self.gallery.folders[..], &[folder.join(SHADERS)]].concat() };
        let (foreign, bad) = (&mut plan.foreign, &mut plan.bad);
        let mut fits = |c: &Choice| match known(c, &with) {
            Ok(ours) => {
                *foreign |= !ours;
                true
            }
            Err(why) => {
                bad.push(format!("the wallpaper {}: {}", clean(&c.shader).chars().take(60).collect::<String>(), clean(&why)));
                false
            }
        };
        kept.all = kept.all.filter(&mut fits);
        kept.monitors.retain(|name, c| !name.is_empty() && name.len() <= 100 && clean(name) == *name && fits(c));
        plan.choice = Some(kept).filter(|k| *k != Kept::of(&self.saved()));
        Ok(plan)
    }

    pub(super) fn look_in(&self, folder: &Path) -> Result<Vec<Found>, String> {
        let plan = self.plan(folder)?;
        let mut out = vec![];
        if !plan.files.is_empty() {
            let here = |name: &str| self.gallery.folders[0].join(name).exists();
            let ours = |name: &str| BUILTIN.iter().any(|b| Path::new(name).file_stem().is_some_and(|s| s == b.0));
            let names = plan.files.iter().take(100).map(|(name, _)| match (here(name), ours(name)) {
                (true, _) => format!("{name} (in place of yours)"),
                (_, true) => format!("{name} (in place of the launcher's)"),
                _ => name.clone(),
            });
            out.push(Found {
                id: FILES.into(),
                title: saved::amount(plan.files.len(), "shader", "shaders"),
                text: names.collect::<Vec<_>>().join(", "),
                warn: "A shader is a program for the graphics card".into(),
            });
        }
        if let Some(kept) = plan.choice {
            let warn = if plan.foreign { "It uses a shader that isn't from the launcher" } else { "" };
            let what = kept.text();
            let text = if what.is_empty() { "No wallpaper".into() } else { what };
            out.push(Found { id: CHOICE.into(), title: "The wallpaper that is on".into(), text, warn: warn.into() });
        }
        match (out.is_empty(), plan.bad.first()) {
            (true, Some(why)) => Err(why.clone()),
            (true, None) => Err(saved::SAME.into()),
            _ => Ok(out),
        }
    }

    pub(super) fn restore_from(self: &Arc<Shared>, folder: &Path, wanted: Option<&[String]>) -> Result<Option<String>, String> {
        let plan = self.plan(folder)?;
        let wants = |id: &str| wanted.is_none_or(|all| all.iter().any(|w| w == id));
        let (mut done, mut swap) = (vec![], saved::Swap::default());
        if wants(FILES) && !plan.files.is_empty() {
            for (name, text) in &plan.files {
                swap.file(self.gallery.folders[0].join(name), text)?;
            }
            done.push(saved::amount(plan.files.len(), "shader", "shaders"));
        }
        let mut swapped = swap.now()?;
        if let Some(kept) = plan.choice.filter(|_| wants(CHOICE)) {
            // The shaders have to be here now.
            let all = kept.choices().try_for_each(|c| known(c, &self.gallery).map(drop));
            let set = all.map_err(|e| format!("{e}. Choose the shaders too")).and_then(|()| self.set_all(&kept));
            set.inspect_err(|_| swapped.back())?;
            done.push("the wallpaper".into());
        }
        drop(swapped);
        if let Some(engine) = self.engine() {
            self.read_shaders(&engine.config());
        }
        let mut text = if done.is_empty() { "No wallpaper".into() } else { format!("Back: {}", done.join(" and ")) };
        if !plan.bad.is_empty() {
            text += &format!(". What can't be used: {}", plan.bad.iter().take(5).cloned().collect::<Vec<_>>().join("; "));
        }
        Ok(Some(text))
    }

    /// While a wallpaper runs, only it writes the file. So it has to end, and starts with what is there then.
    fn set_all(self: &Arc<Shared>, kept: &Kept) -> Result<(), String> {
        let saved = {
            let _no_start = self.starting.lock().unwrap();
            if client::running() {
                client::quit();
                if client::running() {
                    return Err("the wallpaper that runs now doesn't end".into());
                }
            }
            let (mut saved, _) = Saved::open(&self.file());
            // Which shaders have crashed on this computer, the theme and what the battery does to it stay as they are here.
            (saved.all, saved.monitors, saved.still) = (kept.all.clone(), kept.monitors.clone(), kept.still);
            saved.save(&self.file()).map(|()| saved)
        };
        if let Some(engine) = self.engine()
            && saved.as_ref().map_or_else(|_| self.saved().any(), Saved::any)
            && let Err(e) = self.ensure(&engine.config())
        {
            launcher_core::complain(e);
        }
        saved.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Place(PathBuf);
    impl Drop for Place {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Without an engine, so that nothing is started.
    fn shared(dir: &Path) -> Arc<Shared> {
        let folders = vec![dir.join("data/shaders"), dir.join("config/shaders")];
        folders.iter().for_each(|f| std::fs::create_dir_all(f).unwrap());
        Arc::new(Shared { gallery: Gallery { folders }, state: Some(dir.join("state/wallpaper.json")), ..Shared::default() })
    }
    fn choice(shader: &str) -> Choice {
        let follow = [("speed".into(), "todo.open * 0.1".into()), ("size".into(), String::new())].into();
        Choice { shader: shader.into(), params: [("speed".into(), 0.5)].into(), photo: None, follow }
    }

    #[test]
    fn there_and_back() {
        let dir = Place(std::env::temp_dir().join(format!("wallpaper-backup-{}", std::process::id())));
        let at = |name: &str| dir.0.join(name);
        let (old, new, folder) = (shared(&at("old")), shared(&at("new")), at("saved"));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(at("old/data/shaders/sky.frag"), "one").unwrap();
        std::fs::write(at("old/config/shaders/sky.frag"), "the one that counts").unwrap();
        // As a tool that keeps settings in one place does it.
        std::fs::write(at("koi"), "mine").unwrap();
        std::os::unix::fs::symlink(at("koi"), at("old/data/shaders/koi.frag")).unwrap();
        std::fs::File::create(at("old/data/shaders/huge.frag")).unwrap().set_len(LARGEST + 1).unwrap();
        let picture = at("picture.png");
        std::fs::write(&picture, "").unwrap();
        let photo = Choice { photo: Some(picture.clone()), ..choice("photo") };
        let monitors = BTreeMap::from([("eDP-1".to_string(), choice("sky")), ("HDMI-A-1".into(), photo)]);
        let saved = Saved { all: Some(choice("pond")), monitors, still: true, ..Saved::default() };
        saved.save(&old.file()).unwrap();
        let note = old.save_in(&folder).unwrap().unwrap();
        assert_eq!(note, "the picture of your wallpaper, only where it is. huge.frag, because it isn't a shader that can be read");
        assert_eq!(std::fs::read_to_string(folder.join("shaders/sky.frag")).unwrap(), "the one that counts");
        assert_eq!(old.look_in(&folder).unwrap_err(), saved::SAME);

        let found = new.look_in(&folder).unwrap();
        assert_eq!(found[0].text, "koi.frag (in place of the launcher's), sky.frag");
        assert_eq!(found[1].text, "pond, photo on HDMI-A-1, sky on eDP-1");
        assert!(found.iter().all(|f| !f.warn.is_empty()), "code of others is never chosen by itself");
        assert_eq!(new.gallery.files().len(), 0, "looking changes nothing");
        // One without the other.
        assert!(new.restore_from(&folder, Some(&["choice".into()])).unwrap_err().ends_with("Choose the shaders too"));
        assert!(!new.file().exists());
        assert_eq!(new.restore_from(&folder, None).unwrap().unwrap(), "Back: 2 shaders and the wallpaper");
        assert_eq!(Kept::of(&new.saved()), Kept::of(&saved));
        assert_eq!(std::fs::read_to_string(at("new/data/shaders/koi.frag")).unwrap(), "mine");
        std::fs::remove_file(&picture).unwrap();
        std::fs::remove_file(new.file()).unwrap();
        assert!(new.restore_from(&folder, None).unwrap().unwrap().contains("picture.png isn't here"));
        assert_eq!(new.saved().monitors.len(), 1);
    }

    #[test]
    fn nothing_foreign_is_believed() {
        let dir = Place(std::env::temp_dir().join(format!("wallpaper-bad-{}", std::process::id())));
        let at = |name: &str| dir.0.join(name);
        let (here, folder) = (shared(&at("here")), at("saved"));
        std::fs::create_dir_all(folder.join(SHADERS)).unwrap();
        std::fs::write(at("secret.txt"), "secret").unwrap();
        std::fs::write(at("here/config/shaders/mine.frag"), "mine").unwrap();
        let put = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
        let secret = at("secret.txt");
        for bad in [secret.to_str().unwrap(), "photo:/dev/zero", "photo:/nowhere.png", "../secret", "k\u{202e}oi", "color:#12", ""] {
            put(FILE, &serde_json::to_string(&Kept { all: Some(choice(bad)), ..Kept::default() }).unwrap());
            assert!(here.plan(&folder).unwrap().choice.is_none(), "{bad}");
        }
        for (follow, fits) in [("battery / 20", true), ("battery and more", false)] {
            let all = Some(Choice { follow: [("speed".into(), follow.into())].into(), ..choice("koi") });
            put(FILE, &serde_json::to_string(&Kept { all, ..Kept::default() }).unwrap());
            assert_eq!(here.plan(&folder).unwrap().choice.is_some(), fits, "{follow}");
        }
        for bad in ["", "3", &"[".repeat(100_000), r#"{"all":{"shader":"koi","params":{"speed":"x"}}}"#] {
            put(FILE, bad);
            assert!(here.look_in(&folder).is_err() && here.restore_from(&folder, None).is_err(), "{bad:.20}");
        }
        put(FILE, r#"{"all":{"shader":"koi"},"trying":{"koi":0},"theme":3}"#);
        assert_eq!(here.look_in(&folder).unwrap()[0].warn, "", "one of ours needs no question");

        // Never in place of what the user has linked or put into the folder for settings.
        put("shaders/mine.frag", "theirs");
        assert!(here.plan(&folder).unwrap().bad[0].starts_with("mine.frag, because"));
        for bad in ["shaders/notes.txt", "shaders/.x.frag", "shaders/a\nb.frag"] {
            put(bad, "x");
            assert!(here.plan(&folder).is_err(), "{bad}");
            std::fs::remove_file(folder.join(bad)).unwrap();
        }
        std::os::unix::fs::symlink(&secret, folder.join("shaders/link.frag")).unwrap();
        assert!(here.plan(&folder).is_err());
    }
}
