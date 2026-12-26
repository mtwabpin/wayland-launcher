//! What the Nix store knows: from which package a file is, and how much room it takes. Only asks, see `ask.rs`.
use crate::ask::{Question, paths};
use crate::look::Look;
use crate::words::cut;
use crate::world::World;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// For one package it takes a moment, and for the whole system about two seconds, or more on a busy computer.
pub const PATIENCE: Duration = Duration::from_secs(5);
pub const LONG: Duration = Duration::from_secs(20);
/// A large system has about 10 MB in it.
const LIST: usize = 32 << 20;
/// Everything that is installed, as one package. A file right in there belongs to no app.
const COLLECTIONS: [&str; 5] = ["system-path", "user-environment", "home-manager-path", "home-manager-files", "etc"];
/// What a package can be divided into. Part of its name, but not of its version.
const PARTS: [&str; 9] = ["-bin", "-out", "-lib", "-dev", "-man", "-doc", "-data", "-app", "-unwrapped"];

#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    /// Its folder in the store, without the way there: "<hash>-firefox-146.0".
    pub folder: String,
    pub name: String,
    pub version: Option<String>,
}

/// The package that a file is from. `real` is where all links to it lead.
pub fn package(world: &World, real: &Path) -> Option<Package> {
    let folder = real.strip_prefix(world.store()).ok()?.iter().next()?.to_str()?;
    let whole = folder.split_once('-')?.1;
    if COLLECTIONS.contains(&whole) {
        return None;
    }
    let (name, version) = split(whole);
    Some(Package { folder: folder.into(), name: cut(name, 100), version: version.map(|v| cut(v, 100)) })
}

/// By the rule of Nix: the version begins behind the first dash that no letter follows.
fn split(whole: &str) -> (&str, Option<&str>) {
    let at = whole.match_indices('-').map(|(at, _)| at).find(|at| whole[at + 1..].chars().next().is_some_and(|c| !c.is_alphabetic()));
    let Some(at) = at else { return (whole, None) };
    let version = &whole[at + 1..];
    let version = PARTS.iter().find_map(|part| version.strip_suffix(part)).unwrap_or(version);
    (&whole[..at], Some(version).filter(|v| !v.is_empty()))
}

/// Packages by their folder, each with its size and what it needs.
#[derive(Default)]
pub struct Packages(HashMap<String, (u64, Vec<String>)>);

/// What Nix says about one. Older versions have the path in here, newer ones in front of it.
#[derive(Deserialize)]
struct About {
    #[serde(rename = "narSize")]
    size: u64,
    references: Vec<String>,
    #[serde(default)]
    path: String,
}

impl Packages {
    /// These and everything they need. The command only looks things up in the database of Nix, without the network.
    pub fn ask(look: &Look, of: &[PathBuf], patience: Duration) -> Option<Packages> {
        if of.is_empty() {
            return None;
        }
        // The first is for new versions, which want to be told, and the second for old ones, which don't know that word.
        [&["--json-format", "1"][..], &[]].iter().find_map(|format| {
            let before = ["--offline", "--extra-experimental-features", "nix-command", "path-info", "--recursive", "--json"];
            let mut question = Question::new("nix", &[&before, *format].concat(), patience, LIST);
            question.args.extend(paths(of.iter().map(PathBuf::as_path)));
            Packages::read(&look.ask(question)?)
        })
    }

    fn read(text: &str) -> Option<Packages> {
        let folder = |path: &str| path.rsplit('/').next().unwrap_or_default().to_string();
        let one = |path: &str, about: &About| (folder(path), (about.size, about.references.iter().map(|r| folder(r)).collect()));
        let all: HashMap<_, _> = if text.trim_start().starts_with('[') {
            serde_json::from_str::<Vec<About>>(text).ok()?.iter().map(|about| one(&about.path, about)).collect()
        } else {
            // Null is for one that isn't there.
            let all: HashMap<String, Option<About>> = serde_json::from_str(text).ok()?;
            all.iter().filter_map(|(path, about)| Some(one(path, about.as_ref()?))).collect()
        };
        (!all.is_empty()).then_some(Packages(all))
    }

    /// The way from these on, without entering `closed`.
    fn reach<'a>(&'a self, from: impl IntoIterator<Item = &'a str>, closed: Option<&str>) -> HashSet<&'a str> {
        let mut seen = HashSet::new();
        let mut next: Vec<&str> = from.into_iter().collect();
        while let Some(folder) = next.pop() {
            if Some(folder) == closed || !seen.insert(folder) {
                continue;
            }
            next.extend(self.0.get(folder).iter().flat_map(|p| &p.1).map(String::as_str));
        }
        seen
    }

    fn size<'a>(&self, of: impl IntoIterator<Item = &'a str>) -> u64 {
        of.into_iter().filter_map(|folder| self.0.get(folder)).map(|p| p.0).fold(0, u64::saturating_add)
    }

    /// The package with everything it needs.
    pub fn with_needs(&self, package: &str) -> Option<u64> {
        self.0.contains_key(package).then(|| self.size(self.reach([package], None)))
    }

    /// The package with what nothing else needs that is reached from `roots`. None when they don't have it at all.
    pub fn alone(&self, package: &str, roots: &[&str]) -> Option<u64> {
        let known = roots.iter().all(|r| self.0.contains_key(*r)) && self.reach(roots.iter().copied(), None).contains(package);
        let others = self.reach(roots.iter().copied(), Some(package));
        known.then(|| self.size(self.reach([package], None).difference(&others).copied()))
    }
}

/// Where the installed packages hang: the system, and what the user has installed.
pub fn roots(look: &Look) -> Vec<PathBuf> {
    let world = look.world;
    let own = [world.state.join("nix/profile"), world.home.join(".nix-profile")];
    let all = [world.at("run/current-system"), world.at("nix/var/nix/profiles/default")].into_iter().chain(own);
    let mut out: Vec<PathBuf> = all.filter_map(|link| look.real(&link)).filter(|p| p.starts_with(world.store())).collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, output};

    #[test]
    fn versions_are_what_nix_says() {
        for (whole, name, version) in [
            ("firefox-146.0.1", "firefox", Some("146.0.1")),
            ("zed-editor-0.211.0", "zed-editor", Some("0.211.0")),
            ("gtk+3-3.24-dev", "gtk+3", Some("3.24")),
            ("tool-0-unstable-2026-01-02", "tool", Some("0-unstable-2026-01-02")),
            ("some-app.desktop", "some-app.desktop", None),
            ("odd-", "odd-", None),
        ] {
            assert_eq!(split(whole), (name, version), "{whole}");
        }
    }

    #[test]
    fn whose_file_it_is() {
        let t = Folder::new("package");
        let world = t.world();
        t.file("nix/store/aaa-app-1.2-bin/bin/app", "");
        t.file("nix/store/bbb-system-path/bin/own", "");
        t.link("nix/store/aaa-app-1.2-bin/bin/app", "nix/store/bbb-system-path/bin/app");
        t.link("nix/store/bbb-system-path", "run/current-system");
        let of = |file: &str| package(&world, &t.path(file).canonicalize().unwrap_or_default());
        assert_eq!(
            of("run/current-system/bin/app"),
            Some(Package { folder: "aaa-app-1.2-bin".into(), name: "app".into(), version: Some("1.2".into()) })
        );
        assert_eq!((of("run/current-system/bin/own"), of("nix/store/none"), of("nix")), (None, None, None));
    }

    /// system -> app -> own, shared. system -> other -> shared, and the app and its own part need each other.
    const ALL: &str = r#"{"/nix/store/s-system":{"narSize":1,"references":["/nix/store/a-app","/nix/store/o-other"]},
        "/nix/store/a-app":{"narSize":10,"references":["/nix/store/a-app","/nix/store/p-part","/nix/store/l-shared"]},
        "/nix/store/p-part":{"narSize":100,"references":["/nix/store/a-app"]}, "/nix/store/gone":null,
        "/nix/store/o-other":{"narSize":1000,"references":["/nix/store/l-shared"]},
        "/nix/store/l-shared":{"narSize":10000,"references":[]}}"#;

    #[test]
    fn what_only_one_needs() {
        let all = Packages::read(ALL).unwrap();
        assert_eq!((all.with_needs("a-app"), all.alone("a-app", &["s-system"])), (Some(10110), Some(110)));
        assert_eq!((all.alone("l-shared", &["s-system"]), all.alone("a-app", &["o-other"])), (Some(10000), None));
        assert_eq!((all.with_needs("none"), all.alone("a-app", &["none"]), all.alone("a-app", &[])), (None, None, None));
        // An older version of Nix has a list.
        let list = r#"[{"path":"/nix/store/a","narSize":7,"references":["/nix/store/a"]}]"#;
        assert_eq!(Packages::read(list).unwrap().with_needs("a"), Some(7));
        for odd in ["", "{}", "[]", "7", "{\"a\":{\"narSize\":-1}}"] {
            assert!(Packages::read(odd).is_none(), "{odd}");
        }
    }

    /// `nix-store -q --roots` deletes links that lead nowhere, though it sounds like a question. So what may be asked is written down
    /// here.
    #[test]
    fn nix_is_only_asked() {
        let t = Folder::new("asked");
        let asked = t.path("asked");
        t.script("bin/nix", &format!("echo \"$@\" >> '{}'\ncase \"$*\" in *--json-format*) exit 1;; esac\necho '{ALL}'", asked.display()));
        let (world, out) = (std::sync::Arc::new(t.world()), output());
        let look = Look::new(&world, &out);
        let all = Packages::ask(&look, &["/nix/store/a-app".into()], LONG).unwrap();
        assert_eq!(all.with_needs("p-part"), Some(10110));
        let start = "--offline --extra-experimental-features nix-command path-info --recursive --json";
        let want = format!("{start} --json-format 1 /nix/store/a-app\n{start} /nix/store/a-app\n");
        assert_eq!(std::fs::read_to_string(asked).unwrap(), want);
        assert!(Packages::ask(&look, &[], LONG).is_none());
    }
}
