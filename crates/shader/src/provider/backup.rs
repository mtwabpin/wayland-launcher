//! Wallpapers in a backup: which one is on, and the shaders that the user has added. Pictures stay out, since they may be large and are the user's
//! own files: only where they are is written down.
use super::{Shared, full};
use crate::gallery::{BUILTIN, Gallery, is_shader};
use crate::{Choice, Follow, Saved, client};
use launcher_core::entry::clean;
use launcher_core::saved::undo::{self, Keep, Next, Wanted};
use launcher_core::{Found, paths, saved};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FILE: &str = "wallpaper.json";
const SHADERS: &str = "shaders";
const LARGEST: u64 = 1 << 20;
/// All shaders together. They are only read one after the other.
const TOGETHER: u64 = 64 << 20;
/// Shaders, and monitors.
const MANY: usize = 1000;
/// The ids of the pieces.
const FILES: &str = "files";
const CHOICE: &str = "choice";
/// For `backup undo`: the wallpaper as it was, and as it is after the change. None: the user never chose one.
const CHANGED: &str = "changed.json";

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
    /// Names of shaders.
    files: Vec<String>,
    choice: Option<Kept>,
    /// One of the shaders in `choice` isn't from the launcher.
    foreign: bool,
    bad: Vec<String>,
}

/// The files of shaders in a folder. An error for what is no shader: nobody but `save` puts something there.
fn shaders(folder: &Path) -> Result<Vec<String>, String> {
    let entries = match folder.read_dir() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        entries => entries.map_err(|e| e.to_string())?,
    };
    let (mut all, mut size) = (vec![], 0);
    for entry in entries.take(MANY + 1).flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(['.', '-']) || name.len() > 100 || clean(&name) != name || !is_shader(Path::new(&name)) {
            return Err(format!("“{}” isn't the name of a shader", clean(&name).chars().take(60).collect::<String>()));
        }
        let text = saved::read(&entry.path(), LARGEST)?;
        if std::str::from_utf8(&text).is_err() {
            return Err(format!("{name} isn't a text"));
        }
        size += text.len() as u64;
        if size > TOGETHER {
            return Err(format!("the shaders have more than {} MB together", TOGETHER >> 20));
        }
        all.push(name);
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
        let mut room = TOGETHER;
        for (name, path) in all {
            // What a link leads to counts here, too.
            let text = path.canonicalize().map_err(|e| e.to_string()).and_then(|real| saved::read(&real, LARGEST));
            match text {
                Ok(text) if text.len() as u64 > room => {
                    out.push(format!("{}, because all shaders together have more than {} MB", clean(&name), TOGETHER >> 20))
                }
                Ok(text)
                    if std::str::from_utf8(&text).is_ok() && !name.starts_with(['.', '-']) && name.len() <= 100 && clean(&name) == name =>
                {
                    room -= text.len() as u64;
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
        for name in shaders(&folder.join(SHADERS))? {
            let same = |p: &Path| Ok::<bool, String>(saved::read(p, LARGEST)? == saved::read(&folder.join(SHADERS).join(&name), LARGEST)?);
            let stem = |p: &Path| p.file_stem().map(|s| s.to_os_string());
            // The last one counts.
            match here.iter().rfind(|p| stem(p) == stem(Path::new(&name))) {
                Some(p) if p.canonicalize().is_ok_and(|p| same(&p) == Ok(true)) => {}
                Some(p) if p.parent() != self.gallery.folders.first().map(PathBuf::as_path) || !p.ends_with(&name) || p.is_symlink() => {
                    plan.bad.push(format!("{name}, because {} would be in its way", paths::short(p)))
                }
                _ => plan.files.push(name),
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
            let names = plan.files.iter().map(|name| match (here(name), ours(name)) {
                (true, _) => format!("{name} (in place of yours)"),
                (_, true) => format!("{name} (in place of the launcher's)"),
                _ => name.clone(),
            });
            let (text, more) = saved::listing(names.collect(), usize::MAX, ", ", "the folder “shaders”");
            out.push(Found {
                id: FILES.into(),
                title: saved::amount(plan.files.len(), "shader", "shaders"),
                text,
                more,
                warn: "A shader is a program for the graphics card".into(),
            });
        }
        if let Some(kept) = plan.choice {
            let warn = if plan.foreign { "It uses a shader that isn't from the launcher" } else { "" };
            let what = kept.text();
            let text = if what.is_empty() { "No wallpaper".into() } else { what };
            out.push(Found { id: CHOICE.into(), title: "The wallpaper that is on".into(), text, warn: warn.into(), ..Found::default() });
        }
        match (out.is_empty(), plan.bad.first()) {
            (true, Some(why)) => Err(why.clone()),
            (true, None) => Err(saved::SAME.into()),
            _ => Ok(out),
        }
    }

    pub(super) fn restore_from(self: &Arc<Shared>, folder: &Path, wanted: &[String], keep: &Keep) -> Result<Option<String>, String> {
        let plan = self.plan(folder)?;
        let wants = |id: &str| wanted.iter().any(|w| w == id);
        let mut done = vec![];
        let file = |name: &String| Wanted::copy(self.gallery.folders[0].join(name), folder.join(SHADERS).join(name));
        let files: Vec<Wanted> = plan.files.iter().filter(|_| wants(FILES)).map(file).collect();
        done.extend((!files.is_empty()).then(|| saved::amount(files.len(), "shader", "shaders")));
        let choice = plan.choice.filter(|_| wants(CHOICE));
        done.extend(choice.is_some().then(|| "the wallpaper".into()));
        self.all_or_nothing(files, choice, keep, |kept| {
            // The shaders have to be here now.
            let all = kept.choices().try_for_each(|c| known(c, &self.gallery).map(drop));
            all.map_err(|e| format!("{e}. Choose the shaders too"))
        })?;
        if let Some(engine) = self.engine() {
            self.read_shaders(&engine.config());
        }
        let mut text = if done.is_empty() { "No wallpaper".into() } else { format!("Back: {}", done.join(" and ")) };
        if !plan.bad.is_empty() {
            text += &format!(". What can't be used: {}", plan.bad.iter().take(5).cloned().collect::<Vec<_>>().join("; "));
        }
        Ok(Some(text))
    }

    /// Files first, and then the wallpaper that may need them, if `fits` agrees.
    fn all_or_nothing(
        self: &Arc<Shared>,
        files: Vec<Wanted>,
        choice: Option<Kept>,
        keep: &Keep,
        fits: impl FnOnce(&Kept) -> Result<(), String>,
    ) -> Result<(), String> {
        let swap = undo::files(keep, files)?;
        if let Some(new) = &choice {
            let some = |k: &Kept| Some(k.clone()).filter(|k| *k != Kept::default());
            keep.json(CHANGED, &[some(&Kept::of(&self.saved())), some(new)])?;
        }
        keep.ready()?;
        let mut swapped = swap.now()?;
        let set = choice.map_or(Ok(()), |new| fits(&new).and_then(|()| self.set_all(&new)));
        set.map_err(|e| swapped.back_after(e))
    }

    /// The way back from `restore_from`, or from this.
    pub(super) fn undo_from(self: &Arc<Shared>, from: &Path, keep: &Keep) -> Result<Option<String>, String> {
        let (files, mut stay) = undo::files_before(from, keep)?;
        let (n, mut choice) = (files.len(), None);
        if let Some([old, new]) = undo::json::<[Option<Kept>; 2]>(from, CHANGED)? {
            let now = Some(Kept::of(&self.saved())).filter(|k| *k != Kept::default());
            match undo::next(keep, &now, &old, &new) {
                Next::Same => {}
                Next::Stays => stay.push("the wallpaper".into()),
                Next::Back => choice = Some(old.unwrap_or_default()),
            }
        }
        let mut done = vec![];
        done.extend((n > 0).then(|| saved::amount(n, "shader", "shaders")));
        done.extend(choice.is_some().then(|| "the wallpaper".into()));
        self.all_or_nothing(files, choice, keep, |_| Ok(()))?;
        if let Some(engine) = self.engine() {
            self.read_shaders(&engine.config());
        }
        let done = (!done.is_empty()).then(|| format!("As before: {}", done.join(" and ")));
        let text: Vec<String> = done.into_iter().chain(undo::staying(&stay)).collect();
        Ok((!text.is_empty()).then(|| text.join(". ")))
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
            saved.save_on_disk(&self.file()).map(|()| saved)
        };
        if let Some(engine) = self.engine() {
            if saved.as_ref().map_or_else(|_| self.saved().any(), Saved::any)
                && let Err(e) = self.ensure(&engine.config())
            {
                launcher_core::complain(e);
            }
            self.other_colours(&engine);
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

    /// Shaders of one MB each in a folder of a backup, or of somebody.
    fn large(folder: &Path, many: usize) {
        std::fs::create_dir_all(folder).unwrap();
        let text = "/".repeat(LARGEST as usize);
        (0..many).for_each(|n| std::fs::write(folder.join(format!("s{n:03}.frag")), &text).unwrap());
    }

    #[test]
    fn many_large_shaders_are_too_much() {
        let place = Place(std::env::temp_dir().join(format!("shaders-large-{}", std::process::id())));
        let here = shared(&place.0.join("here"));
        large(&place.0.join("backup/shaders"), 65);
        let refused = here.plan(&place.0.join("backup")).err().unwrap();
        assert_eq!(refused, "the shaders have more than 64 MB together");
        assert!(here.restore_from(&place.0.join("backup"), &[FILES.into()], &Keep::default()).is_err());
        // And no backup is made that couldn't come back.
        large(&here.gallery.folders[0], 65);
        std::fs::create_dir(place.0.join("saved")).unwrap();
        let said = here.save_in(&place.0.join("saved")).unwrap().unwrap();
        assert_eq!(said, "s064.frag, because all shaders together have more than 64 MB");
        assert_eq!(shaders(&place.0.join("saved").join(SHADERS)).unwrap().len(), 64);
    }

    /// Each is read when it is its turn. In a process of its own, because the memory of all tests together is counted.
    #[test]
    fn shaders_are_never_all_in_memory() {
        let name = "provider::backup::tests::shaders_are_never_all_in_memory";
        if std::env::var_os("ALONE").is_none() {
            let mut me = std::process::Command::new(std::env::current_exe().unwrap());
            let out = me.args([name, "--exact", "--nocapture"]).env("ALONE", "1").output().unwrap();
            let said = [out.stdout, out.stderr].map(|s| String::from_utf8_lossy(&s).into_owned()).concat();
            assert!(out.status.success() && said.contains("1 passed"), "{said}");
            return;
        }
        let place = Place(std::env::temp_dir().join(format!("shaders-memory-{}", std::process::id())));
        let at = |name: &str| place.0.join(name);
        let here = shared(&at("here"));
        large(&at("backup/shaders"), 40);
        let memory = |line: &str| {
            let status = std::fs::read_to_string("/proc/self/status").unwrap();
            let kb = status.lines().find_map(|l| l.strip_prefix(line)?.trim().strip_suffix(" kB")).unwrap();
            kb.parse::<u64>().unwrap() >> 10
        };
        std::fs::write("/proc/self/clear_refs", "5").unwrap(); // Count the most from here.
        let before = memory("VmRSS:");
        assert_eq!(here.plan(&at("backup")).unwrap().files.len(), 40);
        here.restore_from(&at("backup"), &[FILES.into()], &Keep::new(at("one")).unwrap()).unwrap();
        here.undo_from(&at("one"), &Keep::new(at("two")).unwrap()).unwrap();
        let most = memory("VmHWM:") - before;
        assert!(most < 20, "{most} MB more for 40 MB of shaders");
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
        assert!(new.restore_from(&folder, &["choice".into()], &Keep::default()).unwrap_err().ends_with("Choose the shaders too"));
        assert!(!new.file().exists());
        let all = ["files", "choice"].map(String::from);
        let (one, two) = (at("one"), at("two"));
        std::fs::write(at("new/data/shaders/sky.frag"), "mine").unwrap();
        // The new wallpaper can't be saved, and there is no room for another file: the shaders that have come already go again.
        std::fs::create_dir_all(new.file().with_extension("part")).unwrap();
        assert!(new.restore_from(&folder, &all, &Keep::new(at("zero")).unwrap()).unwrap_err().contains("Can't save"));
        assert_eq!((std::fs::read_to_string(at("new/data/shaders/sky.frag")).unwrap(), new.gallery.files().len()), ("mine".into(), 1));
        std::fs::remove_dir(new.file().with_extension("part")).unwrap();

        assert_eq!(
            new.restore_from(&folder, &all, &Keep::new(one.clone()).unwrap()).unwrap().unwrap(),
            "Back: 2 shaders and the wallpaper"
        );
        // There and back, and there again.
        assert_eq!(new.undo_from(&one, &Keep::new(two.clone()).unwrap()).unwrap().unwrap(), "As before: 2 shaders and the wallpaper");
        assert_eq!((new.gallery.files().len(), Kept::of(&new.saved())), (1, Kept::default()));
        assert_eq!(std::fs::read_to_string(at("new/data/shaders/sky.frag")).unwrap(), "mine");
        assert_eq!(new.undo_from(&one, &Keep::default()).unwrap(), None);
        new.undo_from(&two, &Keep::default()).unwrap();
        assert_eq!(Kept::of(&new.saved()), Kept::of(&saved));
        assert_eq!(std::fs::read_to_string(at("new/data/shaders/koi.frag")).unwrap(), "mine");
        // What the user has chosen or changed since stays, if there was nothing before.
        std::fs::write(at("new/data/shaders/koi.frag"), "changed").unwrap();
        Saved { all: Some(choice("dune")), ..Saved::default() }.save(&new.file()).unwrap();
        let said = new.undo_from(&one, &Keep::default()).unwrap().unwrap();
        assert_eq!(said, "As before: 1 shader. “koi.frag”, “the wallpaper” stay, because you have changed them since");
        new.undo_from(&two, &Keep::default()).unwrap();
        std::fs::remove_file(&picture).unwrap();
        std::fs::remove_file(new.file()).unwrap();
        assert!(new.restore_from(&folder, &all, &Keep::default()).unwrap().unwrap().contains("picture.png isn't here"));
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
            assert!(
                here.look_in(&folder).is_err() && here.restore_from(&folder, &[FILES.into(), CHOICE.into()], &Keep::default()).is_err(),
                "{bad:.20}"
            );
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
