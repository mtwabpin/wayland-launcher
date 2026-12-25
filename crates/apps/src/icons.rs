//! Icon names to files, by the freedesktop icon theme specification, for 32 logical pixels at scale 1 to 2.
//! Instead of asking the disk for every name in every folder, it lists the folders of the themes once.
use crate::desktop::{Stamp, groups, stamp};
use crate::env::Env;
use crate::file;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::{fs, io};

/// Pixels to aim for: 32 at scale 2.
const WANTED: i32 = 64;
/// A picture bigger than this isn't an icon.
const MAX_FILE: u64 = 8 * 1024 * 1024;

/// Names of icons with their files, or None for one that has no file.
pub type Files = BTreeMap<String, Option<PathBuf>>;

/// How to find icons: where themes are, and which ones count, the most important first.
#[derive(Clone, Debug, PartialEq)]
pub struct Places {
    /// Folders with themes in them, and loose icons.
    pub icons: Vec<PathBuf>,
    /// Folders with only loose icons.
    pub pixmaps: Vec<PathBuf>,
    pub theme: Option<String>,
    /// Changes when a theme is installed, removed or replaced.
    stamps: Vec<Option<Stamp>>,
}

impl Places {
    pub fn new(env: &Env, data_dirs: &[PathBuf]) -> Places {
        let mut configs = vec![env.dir("XDG_CONFIG_HOME", ".config")];
        configs.extend(env.dirs("XDG_CONFIG_DIRS", "/etc/xdg"));
        let icons = [env.home().join(".icons")].into_iter().chain(data_dirs.iter().map(|d| d.join("icons"))).collect();
        let pixmaps = data_dirs.iter().map(|d| d.join("pixmaps")).chain(["/usr/share/pixmaps".into()]).collect();
        Places::of(icons, pixmaps, configs.iter().find_map(|dir| chosen_theme(dir)))
    }

    fn of(icons: Vec<PathBuf>, pixmaps: Vec<PathBuf>, theme: Option<String>) -> Places {
        let themes = [theme.as_deref().filter(|t| is_name(t)), Some("hicolor")].into_iter().flatten();
        let inside = themes.flat_map(|t| icons.iter().flat_map(move |d| [d.join(t), d.join(t).join("index.theme")]));
        let stamps = icons.iter().chain(&pixmaps).cloned().chain(inside).map(|p| fs::metadata(p).ok().map(|m| stamp(&m))).collect();
        Places { icons, pixmaps, theme, stamps }
    }
}

/// What was found the last time, for the first moment after a start: looking through the themes means listing hundreds of folders.
/// Anything may be in that file by now, so a path counts only if it passes the same checks as one that was just found.
pub fn remembered<'a>(file: &Path, names: impl Iterator<Item = &'a str>) -> Files {
    let mut old: Files = file::read(file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    let good = |file: &Option<PathBuf>| file.as_ref().is_none_or(|f| f.is_absolute() && usable(f));
    names.filter_map(|name| old.remove_entry(name)).filter(|(_, file)| good(file)).collect()
}

/// Only for the names there are now, so the file doesn't grow for ever.
pub fn remember(file: &Path, files: &Files) -> io::Result<()> {
    let text = serde_json::to_vec(files)?;
    if text.len() as u64 > file::LARGEST {
        return Ok(()); // Nobody would read it.
    }
    launcher_core::paths::private(file.parent().unwrap_or(Path::new("/")))?;
    let temporary = file.with_extension(format!("{}.tmp", std::process::id()));
    let written = fs::write(&temporary, text).and_then(|()| fs::rename(&temporary, file));
    written.inspect_err(|_| drop(fs::remove_file(&temporary)))
}

fn chosen_theme(config: &Path) -> Option<String> {
    let files = [
        ("gtk-4.0/settings.ini", "Settings", "gtk-icon-theme-name"),
        ("gtk-3.0/settings.ini", "Settings", "gtk-icon-theme-name"),
        ("kdeglobals", "Icons", "Theme"),
    ];
    files.iter().find_map(|(name, group, key)| {
        let text = file::read(&config.join(name)).ok()?;
        groups(&text).get(group)?.get(key).map(|t| t.to_string()).filter(|t| !t.is_empty())
    })
}

/// The files for all the names.
pub fn resolve<'a>(names: impl Iterator<Item = &'a str> + Clone, places: &Places) -> Files {
    let found = find(names.clone(), places);
    names.map(|name| (name.to_string(), found.get(name).cloned())).collect()
}

fn find<'a>(names: impl Iterator<Item = &'a str>, places: &Places) -> HashMap<String, PathBuf> {
    let mut out = HashMap::new();
    let mut missing: HashSet<&str> = HashSet::new();
    for name in names.filter(|n| !n.is_empty()) {
        if !name.starts_with('/') {
            missing.insert(name);
        } else if usable(Path::new(name)) {
            out.insert(name.into(), name.into());
        }
    }
    // Some write "app.png" although the specification wants the bare name.
    let mut wanted: HashMap<&str, Vec<&str>> = HashMap::new();
    for full in &missing {
        let bare = [".png", ".svg", ".xpm"].iter().find_map(|e| full.strip_suffix(e)).unwrap_or(full);
        wanted.entry(bare).or_default().push(full);
    }
    let mut take = |found: Best, wanted: &mut HashMap<&str, Vec<&str>>| {
        for (name, (_, file)) in found {
            for full in wanted.remove(name.as_str()).unwrap_or_default() {
                out.insert(full.into(), file.clone());
            }
        }
    };
    // Icons of apps are in the folders for apps, or loose. The other folders are many times as many, so they are only for what is still missing.
    let themes = chain(places);
    for apps in [true, false] {
        for theme in &themes {
            if !wanted.is_empty() {
                take(in_theme(theme, &places.icons, &wanted, apps), &mut wanted);
            }
        }
        if apps && !wanted.is_empty() {
            let mut loose = Best::new();
            for (rank, dir) in places.icons.iter().chain(&places.pixmaps).enumerate() {
                list(dir, &wanted, &mut loose, |svg| rank as i32 * 2 + i32::from(!svg));
            }
            take(loose, &mut wanted);
        }
    }
    out
}

/// The best usable file for each name so far, with how badly it fits: 0 is best.
type Best = HashMap<String, (i32, PathBuf)>;

fn list(dir: &Path, wanted: &HashMap<&str, Vec<&str>>, out: &mut Best, rank: impl Fn(bool) -> i32) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let file = entry.file_name();
        let Some((name, kind)) = file.to_str().and_then(|f| f.rsplit_once('.')) else { continue };
        if matches!(kind, "svg" | "png") && wanted.contains_key(name) {
            let new = (rank(kind == "svg"), entry.path());
            if out.get(name).is_none_or(|old| new < *old) && usable(&new.1) {
                out.insert(name.into(), new);
            }
        }
    }
}

fn usable(file: &Path) -> bool {
    let kind = file.extension().and_then(|e| e.to_str());
    matches!(kind, Some("svg" | "png")) && fs::metadata(file).is_ok_and(|m| file::fits(&m, MAX_FILE) && m.len() > 0)
}

/// A theme's name is a folder's name. Anything else would leave the icon folders.
fn is_name(theme: &str) -> bool {
    !theme.is_empty() && !theme.contains('/') && !theme.starts_with('.')
}

/// The user's theme and the ones it inherits from, then the ones every system has.
fn chain(places: &Places) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut next = vec!["Adwaita".to_string()];
    next.extend(places.theme.clone());
    while let Some(theme) = next.pop() {
        if !is_name(&theme) || theme == "hicolor" || out.contains(&theme) || out.len() > 32 {
            continue;
        }
        let index = index(&theme, &places.icons).unwrap_or_default();
        let parents = groups(&index).get("Icon Theme").and_then(|t| t.get("Inherits").copied()).unwrap_or_default().to_string();
        next.extend(parents.split(',').rev().map(|p| p.trim().to_string()));
        out.push(theme);
    }
    out.push("hicolor".into());
    out
}

fn index(theme: &str, icons: &[PathBuf]) -> Option<String> {
    let found = icons.iter().find_map(|dir| file::read(&dir.join(theme).join("index.theme")).ok());
    found.or_else(|| (theme == "hicolor").then(plain_hicolor))
}

/// Apps put their icons here even where nobody installed the theme itself.
fn plain_hicolor() -> String {
    let sizes = [16, 22, 24, 32, 48, 64, 72, 96, 128, 192, 256, 512];
    let dirs: Vec<String> = sizes.iter().map(|s| format!("{s}x{s}/apps")).collect();
    let mut text = format!("[Icon Theme]\nDirectories=scalable/apps,{}\n[scalable/apps]\nSize=128\nType=Scalable\n", dirs.join(","));
    sizes.iter().zip(&dirs).for_each(|(s, d)| text += &format!("[{d}]\nSize={s}\n"));
    text
}

fn in_theme(theme: &str, icons: &[PathBuf], wanted: &HashMap<&str, Vec<&str>>, apps: bool) -> Best {
    let mut out = Best::new();
    let Some(index) = index(theme, icons) else { return out };
    let index = groups(&index);
    // Most packages bring only a few of the hundreds of folders in the index: one look at each root saves asking for the others.
    let inside = |root: &Path| fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.file_name()).collect::<HashSet<_>>();
    let roots: Vec<_> = icons.iter().map(|d| d.join(theme)).map(|root| (inside(&root), root)).collect();
    let about = index.get("Icon Theme");
    let dirs = ["Directories", "ScaledDirectories"].iter().filter_map(|k| about?.get(k)).flat_map(|d| d.split(','));
    let dirs: HashSet<&str> = dirs.map(str::trim).filter(|d| !d.is_empty() && !d.starts_with('/') && !d.contains("..")).collect();
    let mut dirs: Vec<_> = dirs
        .into_iter()
        .filter_map(|dir| {
            let info = index.get(dir)?;
            let for_apps = info.get("Context").map_or(dir.ends_with("apps"), |c| *c == "Applications");
            let number = |key: &str| info.get(key).and_then(|v| v.parse::<i32>().ok()).filter(|v| (1..=4096).contains(v));
            let pixels = number("Size")? * number("Scale").unwrap_or(1);
            // Themes draw small icons with less detail, so the size counts for SVG too.
            let svg = if info.get("Type").is_some_and(|t| *t == "Scalable") { 0 } else { 1 + (pixels - WANTED).abs() };
            let png = if pixels >= WANTED { 10_000 + pixels - WANTED } else { 20_000 + WANTED - pixels };
            (for_apps == apps).then_some((svg, dir, png))
        })
        .collect();
    dirs.sort();
    let mut seen = HashSet::new();
    for (best, dir, png) in dirs {
        // From here on it only gets worse.
        if wanted.keys().all(|name| out.get(*name).is_some_and(|(rank, _)| *rank < best)) {
            break;
        }
        let top = OsStr::new(dir.split('/').next().unwrap_or_default());
        for folder in roots.iter().filter(|r| r.0.contains(top)).map(|r| r.1.join(dir)) {
            // "16x16@2x" is often a link to "16x16".
            if fs::metadata(&folder).is_ok_and(|m| seen.insert((m.dev(), m.ino()))) {
                list(&folder, wanted, &mut out, |svg| if svg { best } else { png });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn finds_the_best_file() {
        let t = Folder::new("icons");
        let theme = |name: &str, inherits: &str| {
            t.file(&format!("a/icons/{name}/index.theme"), &format!(
                "[Icon Theme]\nName={name}\nInherits={inherits}\nDirectories=16/apps,48/apps,128/apps,scalable/apps,../../evil\nScaledDirectories=32@2/apps\n\
                 [16/apps]\nSize=16\n[48/apps]\nSize=48\n[128/apps]\nSize=128\n[scalable/apps]\nSize=16\nMinSize=8\nMaxSize=512\nType=Scalable\n\
                 [32@2/apps]\nSize=32\nScale=2\n[../../evil]\nSize=64\n"));
        };
        theme("Mine", "Parent,Mine,../x");
        theme("Parent", "Mine,hicolor");
        theme("hicolor", "");
        t.file("a/icons/hicolor/scalable/apps/both.svg", "x");
        t.file("a/icons/Parent/16/apps/both.png", "x");
        for f in [
            "16/apps/sizes.png", "48/apps/sizes.png", "128/apps/sizes.png", "32@2/apps/sizes.png", "scalable/apps/empty.svg",
            "48/apps/vector.svg", "128/apps/vector.png", "16/apps/small.png", "48/apps/small.png", "48/apps/old.xpm",
        ] {
            t.file(&format!("b/icons/hicolor/{f}"), if f.contains("empty") { "" } else { "x" });
        }
        t.file("b/icons/hicolor/16/apps/empty.png", "x");
        t.file("b/pixmaps/loose.png", "x");
        t.file("b/icons/loose.svg", "x");
        t.file("evil/evil.svg", "x");
        t.file("full.png", "x");

        let places = Places::of(vec![t.path("a/icons"), t.path("b/icons"), t.path("none")], vec![t.path("b/pixmaps")], Some("Mine".into()));
        assert_eq!(chain(&places), ["Mine", "Parent", "Adwaita", "hicolor"]);
        let full = t.path("full.png").display().to_string();
        let names = [
            "both", "sizes", "sizes.png", "empty", "vector", "small", "loose", "old", "evil", "../evil", "", &full, "/nowhere.png",
            "/etc/passwd",
        ];
        let found = find(names.into_iter(), &places);
        let get = |n: &str| found.get(n).map(|p| p.strip_prefix(t.path("")).unwrap().display().to_string());
        assert_eq!(get("both").unwrap(), "a/icons/Parent/16/apps/both.png"); // The user's theme comes before a better size.
        assert_eq!(get("sizes").unwrap(), "b/icons/hicolor/32@2/apps/sizes.png");
        assert_eq!(get("sizes.png"), get("sizes"));
        assert_eq!(get("empty").unwrap(), "b/icons/hicolor/16/apps/empty.png");
        assert_eq!(get("vector").unwrap(), "b/icons/hicolor/48/apps/vector.svg");
        assert_eq!(get("small").unwrap(), "b/icons/hicolor/48/apps/small.png");
        assert_eq!(get("loose").unwrap(), "b/icons/loose.svg");
        assert_eq!(get(&full).unwrap(), "full.png");
        assert_eq!(found.len(), 8);
    }

    #[test]
    fn folders_for_apps_come_first_and_the_others_help_out() {
        let t = Folder::new("contexts");
        t.file(
            "icons/T/index.theme",
            "[Icon Theme]\nDirectories=big/places,small/things,small/places\n[big/places]\nSize=64\nContext=Places\n\
            [small/things]\nSize=16\nContext=Applications\n[small/places]\nSize=16\nContext=Places\n",
        );
        for f in
            ["big/places/both.svg", "small/things/both.png", "small/places/folder.svg", "big/places/folder.png", "small/places/other.png"]
        {
            t.file(&format!("icons/T/{f}"), "x");
        }
        t.file("icons/hicolor/64x64/apps/other.png", "x");
        t.file("icons/T/small/places/loose.svg", "x");
        t.file("icons/loose.png", "x");
        let found = find(["both", "folder", "other", "loose"].into_iter(), &Places::of(vec![t.path("icons")], vec![], Some("T".into())));
        for (name, file) in [
            ("both", "T/small/things/both.png"),
            ("folder", "T/small/places/folder.svg"),
            ("other", "hicolor/64x64/apps/other.png"),
            ("loose", "loose.png"),
        ] {
            assert_eq!(found[name], t.path(&format!("icons/{file}")), "{name}");
        }
    }

    #[test]
    fn works_without_a_theme_index() {
        let t = Folder::new("no-index");
        t.file("icons/hicolor/256x256/apps/app.png", "x");
        let places = Places::of(vec![t.path("icons")], vec![], None);
        let found = resolve(["app", "no", "app"].into_iter(), &places);
        assert_eq!((&found["app"], &found["no"]), (&Some(t.path("icons/hicolor/256x256/apps/app.png")), &None));
    }

    #[test]
    fn reads_the_chosen_theme() {
        let t = Folder::new("theme");
        assert_eq!(chosen_theme(&t.path("")), None);
        t.file("kdeglobals", "[General]\nTheme=no\n[Icons]\nTheme=breeze-dark\n");
        assert_eq!(chosen_theme(&t.path("")).unwrap(), "breeze-dark");
        t.file("gtk-3.0/settings.ini", "[Settings]\n#gtk-icon-theme-name=x\ngtk-icon-theme-name = Papirus\n");
        assert_eq!(chosen_theme(&t.path("")).unwrap(), "Papirus");
    }

    #[test]
    fn remembers_only_what_is_still_true() {
        let t = Folder::new("remembered");
        let (a, b) = (t.file("a.png", "x"), t.file("b.svg", "x"));
        let cache = t.path("cache/icons.json");
        let all = ["a", "b", "none"];
        assert_eq!(remembered(&cache, all.into_iter()), Files::new());
        let files: Files = [("a".into(), Some(a.clone())), ("b".into(), Some(b.clone())), ("none".into(), None)].into();
        remember(&cache, &files).unwrap();
        assert_eq!(remembered(&cache, all.into_iter().chain(["a", "new"])), files);
        fs::remove_file(&b).unwrap();
        assert_eq!(remembered(&cache, ["b", "none"].into_iter()), Files::from([("none".into(), None)]));
        assert_eq!(fs::read_dir(t.path("cache")).unwrap().count(), 1);

        // Whatever somebody writes into it.
        t.pipe("pipe.png");
        fs::File::create(t.path("sparse.png")).unwrap().set_len(200 << 30).unwrap();
        std::os::unix::fs::symlink("/dev/zero", t.path("zero.png")).unwrap();
        for bad in ["pipe.png", "sparse.png", "zero.png", ""] {
            t.file("cache/icons.json", &serde_json::to_string(&Files::from([("a".into(), Some(t.path(bad)))])).unwrap());
            assert_eq!(remembered(&cache, all.into_iter()), Files::new(), "{bad}");
        }
        for text in
            ["", "{", "[]", "{\"a\": 3}", "{\"a\": \"a.png\"}", "{\"a\": \"/etc/passwd\"}", &"[".repeat(100_000), &" ".repeat(2 << 20)]
        {
            t.file("cache/icons.json", text);
            assert_eq!(remembered(&cache, all.into_iter()), Files::new(), "{:.20}", text);
        }
        fs::remove_file(&cache).unwrap();
        t.pipe("cache/icons.json");
        assert_eq!(remembered(&cache, all.into_iter()), Files::new());
        // Too much is not kept at all, and the one from before stays readable.
        fs::remove_file(&cache).unwrap();
        remember(&cache, &files).unwrap();
        remember(&cache, &(0..20_000).map(|i| (format!("{i:0100}"), None)).collect()).unwrap();
        assert!(fs::metadata(&cache).unwrap().len() < 1000);
    }
}
