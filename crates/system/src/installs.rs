//! `installs [<n>]`: apps that came, went and changed. NixOS keeps each version of the system until somebody deletes it, and in each lie
//! the desktop files of its apps, so nothing has to be written down beforehand.
use crate::nix;
use crate::world::{World, read};
use launcher_core::entry::clean;
use launcher_core::{Block, Line, Output, Tone};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

const USUAL: usize = 20;
/// Versions of the system to look at, and apps in each.
const GENERATIONS: usize = 200;
const APPS: usize = 2000;

#[derive(Clone, Debug, PartialEq)]
struct App {
    name: String,
    version: Option<String>,
}
/// By the name of the desktop file.
type Apps = BTreeMap<String, App>;

pub fn show(world: &World, most: &str, out: &Output) -> Result<(), String> {
    let most = match most {
        "" => USUAL,
        n => n.parse().ok().filter(|n| (1..=1000).contains(n)).ok_or("type how many you want to see: installs 50")?,
    };
    let all = generations(world);
    if all.is_empty() {
        return Err("only NixOS and Nix keep what was installed before, so nothing is known about it here".into());
    }
    // With many versions and a busy disk it takes some seconds.
    let at = out.block(Block::Text(vec![Line::toned(&format!("Comparing {} versions", all.len()), Tone::Dim)]));
    let mut known = HashMap::new();
    let mut lines: Vec<Line> = vec![];
    let oldest = all.first().map(|g| g.when).unwrap_or_default();
    let mut before: HashMap<&PathBuf, Apps> = HashMap::new();
    let mut news: Vec<(i64, Vec<Line>)> = vec![];
    for generation in &all {
        if out.stopped() {
            out.set(at, Block::Text(vec![Line::toned("Stopped", Tone::Dim)]));
            return Ok(());
        }
        let apps = apps(world, &generation.path, &mut known);
        if let Some(old) = before.get(&generation.of) {
            news.push((generation.when, differences(old, &apps)));
        }
        before.insert(&generation.of, apps);
    }
    news.sort_by_key(|n| std::cmp::Reverse(n.0));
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
    Ok(())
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
fn generations(world: &World) -> Vec<Generation> {
    let folders = [world.at("nix/var/nix/profiles"), world.state.join("nix/profiles")];
    let mut out: Vec<Generation> = vec![];
    for folder in folders {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some((of, number)) = name.strip_suffix("-link").and_then(|n| n.rsplit_once('-')) else { continue };
            // The time of the link itself. In the store everything is from 1970.
            if let (Ok(number), Ok(meta)) = (number.parse(), entry.metadata())
                && entry.path().exists()
            {
                out.push(Generation { of: folder.join(of), number, path: entry.path(), when: meta.mtime() });
            }
        }
    }
    // Two can be from the same second.
    out.sort_by_key(|g| (g.when, g.number));
    let over = out.len().saturating_sub(GENERATIONS);
    out.drain(..over);
    out
}

/// The apps of one version. `known` has the files that were read already: most are the same as in the version before.
fn apps(world: &World, generation: &Path, known: &mut HashMap<PathBuf, Option<App>>) -> Apps {
    let mut folders = vec![generation.join("share/applications"), generation.join("sw/share/applications")];
    // Those of the user in the configuration of the system. Not those of other users.
    if let Some(me) = world.home.file_name() {
        folders.push(generation.join("etc/profiles/per-user").join(me).join("share/applications"));
    }
    let mut out = Apps::new();
    for entry in folders.iter().filter_map(|f| fs::read_dir(f).ok()).flat_map(|all| all.flatten().take(APPS)) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(real) = entry.path().canonicalize().ok().filter(|_| name.ends_with(".desktop")) else { continue };
        let app = known.entry(real.clone()).or_insert_with(|| {
            let text = read(&real);
            // Only the first part is about the app itself, the others are about its actions.
            let main = text.split("\n[").next().unwrap_or_default();
            let value = |key: &str| main.lines().find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == key)).map(|(_, v)| v.trim());
            let shown = value("NoDisplay") != Some("true") && value("Hidden") != Some("true");
            let version = nix::package(world, &real).and_then(|p| p.version);
            shown.then_some(App { name: clean(value("Name")?), version })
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
