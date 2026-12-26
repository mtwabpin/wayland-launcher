//! `installs [<n>]`: apps that came, went and changed. NixOS keeps each version of the system until somebody deletes it, and in each lie
//! the desktop files of its apps, so nothing has to be written down beforehand.
//!
//! The log keeps this on the disk. All of it comes from the Nix store, which every user of the computer can read, and there are only names and versions of
//! apps in it, no paths. A link in there can lead to a file that only its owner may read, so a desktop file outside the store is left out.
use crate::disks::Mounts;
use crate::look::{BUSY, Look, Pulse};
use crate::nix;
use crate::words::cut;
use crate::world::{World, read};
use launcher_core::{Block, Line, Output, Tone};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const USUAL: usize = 20;
/// Versions of the system to look at, and apps in each.
const GENERATIONS: usize = 200;
const APPS: usize = 2000;
/// Links to look through for them.
const LINKS: usize = 20_000;

#[derive(Clone, Debug, PartialEq)]
struct App {
    name: String,
    version: Option<String>,
}
/// By the name of the desktop file.
type Apps = BTreeMap<String, App>;

pub fn show(world: &Arc<World>, most: &str, out: &Output) -> Result<(), String> {
    let most = match most {
        "" => USUAL,
        n => n.parse().ok().filter(|n| (1..=1000).contains(n)).ok_or("type how many you want to see: installs 50")?,
    };
    let look = Look::kept(world, out);
    let all = generations(&look);
    if all.is_empty() {
        return Err(look.nothing("only NixOS and Nix keep what was installed before, so nothing is known about it here"));
    }
    // With many versions and a busy disk it takes some seconds.
    let at = out.block(Block::Text(vec![Line::toned(&format!("Comparing {} versions", all.len()), Tone::Dim)]));
    let mut lines: Vec<Line> = vec![];
    let oldest = all.first().map(|g| g.when).unwrap_or_default();
    let (there, mounts) = (world.clone(), look.mounts.clone());
    let Some(news) = look.at(&world.store(), move |pulse| news(&there, &mounts, &all, pulse)).flatten() else {
        let stopped = Line::toned("Stopped", Tone::Dim);
        out.set(at, Block::Text(if out.stopped() { vec![stopped] } else { vec![] }));
        return match () {
            () if out.stopped() => Ok(()),
            () if look.busy() => Err(BUSY.into()),
            () => Err("the Nix store doesn’t answer".into()),
        };
    };
    let mut left = most;
    for (when, changes) in news.into_iter().filter(|n| !n.1.is_empty()) {
        if left == 0 {
            break;
        }
        lines.push(Line::toned(&date(when), Tone::Dim));
        lines.extend(changes.into_iter().take(left).inspect(|_| left -= 1));
    }
    if lines.is_empty() {
        lines.push(Line::plain("No app came, went or changed"));
    }
    lines.push(Line::toned(&format!("The oldest version that is still there is from {}", date(oldest)), Tone::Dim));
    out.set(at, Block::Text(lines));
    look.end();
    Ok(())
}

/// What changed when, the newest first. None: somebody stopped it.
fn news(world: &World, mounts: &Mounts, all: &[Generation], pulse: &Pulse) -> Option<Vec<(i64, Vec<Line>)>> {
    let mut known = HashMap::new();
    let mut before: HashMap<&PathBuf, Apps> = HashMap::new();
    let mut news = vec![];
    for generation in all {
        let apps = apps(world, mounts, &generation.path, &mut known, pulse);
        if !pulse.beat() {
            return None;
        }
        if let Some(old) = before.get(&generation.of) {
            news.push((generation.when, differences(old, &apps)));
        }
        before.insert(&generation.of, apps);
    }
    news.reverse();
    Some(news)
}

struct Generation {
    /// "…/system", so that those of the system aren't compared with the user's own.
    of: PathBuf,
    number: u64,
    path: PathBuf,
    /// Seconds since 1970.
    when: i64,
}

/// "system-7-link" and so on, the oldest first. When there are too many, the oldest are left out.
fn generations(look: &Look) -> Vec<Generation> {
    let folders = [look.world.at("nix/var/nix/profiles"), look.world.state.join("nix/profiles")];
    // One of them is in the home folder, which can be on another computer.
    let all = folders.map(|folder| {
        let (place, mounts) = (look.real(&folder)?, look.mounts.clone());
        look.at(&place.clone(), move |pulse| links(&place, &mounts, pulse))
    });
    let mut out = in_order(all.into_iter().flatten().flatten().collect());
    let over = out.len().saturating_sub(GENERATIONS);
    out.drain(..over);
    out
}

/// The oldest first. In one profile the numbers say which that is, because the clock can have been wrong when a version was made. Between two profiles only
/// the time can tell, and there a version is never older than the one before it.
fn in_order(mut all: Vec<Generation>) -> Vec<Generation> {
    all.sort_by(|a, b| (&a.of, a.number).cmp(&(&b.of, b.number)));
    let mut newest: HashMap<PathBuf, i64> = HashMap::new();
    all.sort_by_cached_key(|g| {
        let when = newest.entry(g.of.clone()).or_insert(g.when);
        *when = g.when.max(*when);
        *when
    });
    all
}

fn links(folder: &Path, mounts: &Mounts, pulse: &Pulse) -> Vec<Generation> {
    let mut out = vec![];
    for entry in fs::read_dir(folder).into_iter().flatten().flatten().take(LINKS).take_while(|_| pulse.beat()) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((of, number)) = name.strip_suffix("-link").and_then(|n| n.rsplit_once('-')) else { continue };
        // The time of the link itself. In the store everything is from 1970.
        if let (Ok(number), Ok(meta)) = (number.parse(), entry.metadata())
            && mounts.near(&entry.path(), pulse).is_some_and(|real| real.exists())
        {
            out.push(Generation { of: folder.join(of), number, path: entry.path(), when: meta.mtime() });
        }
    }
    out
}

/// The apps of one version. `known` has the files that were read already: most are the same as in the version before.
fn apps(world: &World, mounts: &Mounts, generation: &Path, known: &mut HashMap<PathBuf, Option<App>>, pulse: &Pulse) -> Apps {
    let mut folders = vec![generation.join("share/applications"), generation.join("sw/share/applications")];
    // Those of the user in the configuration of the system. Not those of other users.
    if let Some(me) = world.home.file_name() {
        folders.push(generation.join("etc/profiles/per-user").join(me).join("share/applications"));
    }
    let mut out = Apps::new();
    let folders = folders.iter().filter_map(|f| fs::read_dir(mounts.near(f, pulse)?).ok());
    for entry in folders.flat_map(|all| all.flatten().take(APPS)).take_while(|_| pulse.beat()) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let real = if name.ends_with(".desktop") { mounts.near(&entry.path(), pulse) } else { None };
        let Some(real) = real.filter(|real| real.starts_with(world.store()) && real.is_file()) else { continue };
        let app = known.entry(real.clone()).or_insert_with(|| {
            let text = read(&real);
            // Only the first part is about the app itself, the others are about its actions.
            let main = text.split("\n[").next().unwrap_or_default();
            let value = |key: &str| main.lines().find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == key)).map(|(_, v)| v.trim());
            let shown = value("NoDisplay") != Some("true") && value("Hidden") != Some("true");
            let version = nix::package(world, &real).and_then(|p| p.version);
            shown.then_some(App { name: cut(value("Name")?, 100), version })
        });
        if let Some(app) = app {
            out.insert(name, app.clone());
        }
    }
    out
}

fn differences(old: &Apps, new: &Apps) -> Vec<Line> {
    let named = |app: &App| app.version.as_ref().map_or(app.name.clone(), |v| format!("{} {v}", app.name));
    let mut lines = vec![];
    for (_, app) in new.iter().filter(|(id, _)| !old.contains_key(*id)) {
        lines.push(Line::toned(&format!("+ {}", named(app)), Tone::Good));
    }
    for (id, app) in new {
        if let Some(App { version: Some(before), .. }) = old.get(id)
            && let Some(now) = &app.version
            && before != now
        {
            lines.push(Line::plain(&format!("↑ {} {before} → {now}", app.name)));
        }
    }
    for (_, app) in old.iter().filter(|(id, _)| !new.contains_key(*id)) {
        lines.push(Line::toned(&format!("− {}", named(app)), Tone::Warn));
    }
    lines
}

/// "25 December 2026, 18:05"
fn date(when: i64) -> String {
    let at = jiff::Timestamp::from_second(when).unwrap_or_default().to_zoned_datetime(jiff::tz::TimeZone::system());
    jiff::fmt::strtime::format("%-d %B %Y, %H:%M", &at).unwrap_or_default()
}
