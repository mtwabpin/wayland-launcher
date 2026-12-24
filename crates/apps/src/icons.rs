//! Icon names to files, by the freedesktop icon theme specification, for 32 logical pixels at scale 1 to 2.
//! Instead of asking the disk for every name in every folder, it lists the folders of the themes once.
use crate::env::Env;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Pixels to aim for: 32 at scale 2.
const WANTED: i32 = 64;
/// A picture bigger than this isn't an icon.
const MAX_FILE: u64 = 8 * 1024 * 1024;

/// How to find icons: where themes are, and which ones count, the most important first.
pub struct Places {
    /// Folders with themes in them, and loose icons.
    pub icons: Vec<PathBuf>,
    /// Folders with only loose icons.
    pub pixmaps: Vec<PathBuf>,
    pub theme: Option<String>,
}

impl Places {
    pub fn new(env: &Env, data_dirs: &[PathBuf]) -> Places {
        let mut configs = vec![env.dir("XDG_CONFIG_HOME", ".config")];
        configs.extend(env.dirs("XDG_CONFIG_DIRS", "/etc/xdg"));
        Places {
            icons: [env.home().join(".icons")].into_iter().chain(data_dirs.iter().map(|d| d.join("icons"))).collect(),
            pixmaps: data_dirs.iter().map(|d| d.join("pixmaps")).chain(["/usr/share/pixmaps".into()]).collect(),
            theme: configs.iter().find_map(|dir| chosen_theme(dir)),
        }
    }
}

fn chosen_theme(config: &Path) -> Option<String> {
    let files = [
        ("gtk-4.0/settings.ini", "Settings", "gtk-icon-theme-name"),
        ("gtk-3.0/settings.ini", "Settings", "gtk-icon-theme-name"),
        ("kdeglobals", "Icons", "Theme"),
    ];
    files.iter().find_map(|(file, group, key)| {
        let ini = ini(&fs::read_to_string(config.join(file)).ok()?);
        ini.get(*group)?.get(*key).cloned().filter(|t| !t.is_empty())
    })
}

fn ini(text: &str) -> HashMap<String, HashMap<String, String>> {
    let mut out: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut group = String::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            group = name.into();
        } else if let Some((key, value)) = line.split_once('=').filter(|_| !line.starts_with('#')) {
            out.entry(group.clone()).or_default().insert(key.trim().into(), value.trim().into());
        }
    }
    out
}

/// Files for all the names that have one.
pub fn resolve<'a>(names: impl Iterator<Item = &'a str>, places: &Places) -> HashMap<String, PathBuf> {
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
    let mut take = |found: Candidates, wanted: &mut HashMap<&str, Vec<&str>>| {
        for (name, mut files) in found {
            files.sort();
            if let Some((_, file)) = files.into_iter().find(|(_, f)| usable(f)) {
                for full in wanted.remove(name.as_str()).unwrap_or_default() {
                    out.insert(full.into(), file.clone());
                }
            }
        }
    };
    for theme in chain(places) {
        if wanted.is_empty() {
            break;
        }
        take(in_theme(&theme, &places.icons, &wanted), &mut wanted);
    }
    let mut loose = Candidates::new();
    for (rank, dir) in places.icons.iter().chain(&places.pixmaps).enumerate() {
        list(dir, &wanted, &mut loose, |svg| rank as i32 * 2 + i32::from(!svg));
    }
    take(loose, &mut wanted);
    out
}

/// Files for each name with how badly they fit: 0 is best.
type Candidates = HashMap<String, Vec<(i32, PathBuf)>>;

fn list(dir: &Path, wanted: &HashMap<&str, Vec<&str>>, out: &mut Candidates, rank: impl Fn(bool) -> i32) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let file = entry.file_name();
        let Some((name, kind)) = file.to_str().and_then(|f| f.rsplit_once('.')) else { continue };
        if matches!(kind, "svg" | "png") && wanted.contains_key(name) {
            out.entry(name.into()).or_default().push((rank(kind == "svg"), entry.path()));
        }
    }
}

fn usable(file: &Path) -> bool {
    let kind = file.extension().and_then(|e| e.to_str());
    matches!(kind, Some("svg" | "png")) && fs::metadata(file).is_ok_and(|m| m.is_file() && m.len() > 0 && m.len() <= MAX_FILE)
}

/// The user's theme and the ones it inherits from, then the ones every system has.
fn chain(places: &Places) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut next = vec!["Adwaita".to_string()];
    next.extend(places.theme.clone());
    while let Some(theme) = next.pop() {
        // A theme's name is a folder's name. Anything else would leave the icon folders.
        let bad = theme.is_empty() || theme.contains('/') || theme.starts_with('.');
        if bad || theme == "hicolor" || out.contains(&theme) || out.len() > 32 {
            continue;
        }
        let parents = index(&theme, &places.icons).and_then(|i| i.get("Icon Theme")?.get("Inherits").cloned()).unwrap_or_default();
        next.extend(parents.split(',').rev().map(|p| p.trim().to_string()));
        out.push(theme);
    }
    out.push("hicolor".into());
    out
}

fn index(theme: &str, icons: &[PathBuf]) -> Option<HashMap<String, HashMap<String, String>>> {
    let found = icons.iter().find_map(|dir| Some(ini(&fs::read_to_string(dir.join(theme).join("index.theme")).ok()?)));
    found.or_else(|| (theme == "hicolor").then(plain_hicolor))
}

/// Apps put their icons here even where nobody installed the theme itself.
fn plain_hicolor() -> HashMap<String, HashMap<String, String>> {
    let sizes = [16, 22, 24, 32, 48, 64, 72, 96, 128, 192, 256, 512];
    let dirs: Vec<String> = sizes.iter().map(|s| format!("{s}x{s}/apps")).collect();
    let mut text = format!("[Icon Theme]\nDirectories=scalable/apps,{}\n[scalable/apps]\nSize=128\nType=Scalable\n", dirs.join(","));
    sizes.iter().zip(&dirs).for_each(|(s, d)| text += &format!("[{d}]\nSize={s}\n"));
    ini(&text)
}

fn in_theme(theme: &str, icons: &[PathBuf], wanted: &HashMap<&str, Vec<&str>>) -> Candidates {
    let mut out = Candidates::new();
    let Some(index) = index(theme, icons) else { return out };
    let roots: Vec<PathBuf> = icons.iter().map(|d| d.join(theme)).filter(|d| d.is_dir()).collect();
    let about = index.get("Icon Theme");
    let dirs = ["Directories", "ScaledDirectories"].iter().filter_map(|k| about?.get(*k)).flat_map(|d| d.split(','));
    let mut seen = HashSet::new();
    for dir in dirs.map(str::trim).filter(|d| !d.is_empty() && !d.starts_with('/') && !d.contains("..") && seen.insert(*d)) {
        let Some(info) = index.get(dir) else { continue };
        let number = |key: &str| info.get(key).and_then(|v| v.parse::<i32>().ok()).filter(|v| (1..=4096).contains(v));
        let Some(size) = number("Size") else { continue };
        let pixels = size * number("Scale").unwrap_or(1);
        let scalable = info.get("Type").is_some_and(|t| t == "Scalable");
        let rank = |svg: bool| match (svg, scalable) {
            (true, true) => 0,
            // Themes draw small icons with less detail, so the size counts for SVG too.
            (true, false) => 1 + (pixels - WANTED).abs(),
            (false, _) if pixels >= WANTED => 10_000 + pixels - WANTED,
            (false, _) => 20_000 + WANTED - pixels,
        };
        roots.iter().for_each(|root| list(&root.join(dir), wanted, &mut out, rank));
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
        for f in ["16/apps/sizes.png", "48/apps/sizes.png", "128/apps/sizes.png", "32@2/apps/sizes.png", "scalable/apps/empty.svg", "48/apps/vector.svg",
            "128/apps/vector.png", "16/apps/small.png", "48/apps/small.png", "48/apps/old.xpm"] {
            t.file(&format!("b/icons/hicolor/{f}"), if f.contains("empty") { "" } else { "x" });
        }
        t.file("b/icons/hicolor/16/apps/empty.png", "x");
        t.file("b/pixmaps/loose.png", "x");
        t.file("b/icons/loose.svg", "x");
        t.file("evil/evil.svg", "x");
        t.file("full.png", "x");

        let places = Places {
            icons: vec![t.path("a/icons"), t.path("b/icons"), t.path("none")],
            pixmaps: vec![t.path("b/pixmaps")],
            theme: Some("Mine".into()),
        };
        assert_eq!(chain(&places), ["Mine", "Parent", "Adwaita", "hicolor"]);
        let full = t.path("full.png").display().to_string();
        let names = ["both", "sizes", "sizes.png", "empty", "vector", "small", "loose", "old", "evil", "../evil", "", &full, "/nowhere.png", "/etc/passwd"];
        let found = resolve(names.into_iter(), &places);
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
    fn works_without_a_theme_index() {
        let t = Folder::new("no-index");
        t.file("icons/hicolor/256x256/apps/app.png", "x");
        let places = Places { icons: vec![t.path("icons")], pixmaps: vec![], theme: None };
        assert_eq!(resolve(["app"].into_iter(), &places)["app"], t.path("icons/hicolor/256x256/apps/app.png"));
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
}
