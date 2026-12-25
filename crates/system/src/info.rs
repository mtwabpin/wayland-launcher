//! `info <app>`: where it comes from, what it starts, what it takes. What isn't known isn't shown.
use crate::nix::{self, Package, Packages};
use crate::processes::{self, Signs};
use crate::words::{count, fact, size, time};
use crate::world::World;
use crate::{flatpak, traces};
use launcher_apps::Details;
use launcher_core::{Block, Line, Output, Tone};
use std::path::{Path, PathBuf};

pub fn show(world: &World, app: &Details, out: &Output) {
    out.block(Block::List(app.items.clone()));
    let known = Known::new(world, app);
    let packed = known.flatpak.map(|id| flatpak::about(world, id, out)).unwrap_or_default();
    let mut facts = vec![];
    let version = packed.version.clone().or(known.package.as_ref().and_then(|p| p.version.clone()));
    facts.extend(version.map(|v| fact("Version", &v)));
    facts.extend(from(world, &app.file, &known, packed.origin.as_deref()).map(|f| fact("From", &f)));
    facts.push(fact("Starts", &app.command.join(" ")));
    if app.program.is_none() {
        facts.push(Line::toned(&format!("The program {} isn't installed", app.command[0]), Tone::Warn));
    }
    facts.push(fact("Desktop file", &world.short(&app.file)));
    facts.extend(runs(world, &known));
    facts.extend(packed.size.map(|s| fact("Size", &size(s))));
    // What follows takes longer, so this is on the screen already.
    let at = out.block(Block::Text(facts));
    if let Some(package) = &known.package {
        room(world, package, at, out);
    }
    let folders = known.flatpak.map(|id| vec![world.home.join(".var/app").join(id)]).unwrap_or_else(|| traces::find(world, &known.names));
    let label = if known.flatpak.is_some() { "Its own files" } else { "Folder with its name" };
    for folder in folders.into_iter().filter(|f| f.is_dir()) {
        let Some(trace) = traces::measure(folder, out) else { continue };
        let more = if trace.whole { "" } else { "more than " };
        out.append(at, vec![fact(label, &format!("{}  ·  {more}{}", world.short(&trace.folder), size(trace.bytes)))]);
    }
}

struct Known<'a> {
    flatpak: Option<&'a str>,
    /// In the Nix store.
    package: Option<Package>,
    /// What it may be called elsewhere.
    names: Vec<String>,
    signs: Signs,
    /// The program isn't only this app: a browser that shows a single page, a terminal with a program in it, an office with several parts.
    shared: bool,
}

/// Whether a program with these arguments is the app, and nothing else is the same program with others. "--name firefox" says nothing new.
fn alone<'a>(args: &[String], names: impl Iterator<Item = &'a String>) -> bool {
    const HARMLESS: [&str; 7] = ["--name", "--class", "--new-window", "--no-sandbox", "--uri", "--url", "--open-url"];
    let names: Vec<String> = names.map(|n| n.to_lowercase()).collect();
    args.iter().all(|arg| match arg.split_once('=') {
        _ if names.contains(&arg.to_lowercase()) => true,
        Some((flag, value)) => HARMLESS.contains(&flag) && (value.is_empty() || names.contains(&value.to_lowercase())),
        None => HARMLESS.contains(&arg.as_str()),
    })
}

impl<'a> Known<'a> {
    fn new(world: &World, app: &'a Details) -> Known<'a> {
        let flatpak = flatpak::id(&app.command);
        let id = app.id.strip_suffix(".desktop").unwrap_or(&app.id);
        // "org.mozilla.firefox" is called "firefox" in most places.
        let last = (id.matches('.').count() >= 2).then(|| id.rsplit('.').next().unwrap_or_default());
        let mut names: Vec<String> = [Some(id), last, Some(app.window.as_str())].into_iter().flatten().map(String::from).collect();
        names.retain(|n| !n.is_empty());
        let program = app.program.as_deref();
        let own = program.and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        let shared = flatpak.is_some() || !alone(&app.command[1..], names.iter().chain(&own));
        let (program, own) = if shared { (None, None) } else { (program, own) };
        names.extend(own.clone());
        let of_file = nix::package(world, &app.file);
        let of_program = program.and_then(|p| nix::package(world, p));
        let folders = of_file.iter().chain(&of_program).filter(|_| !shared).map(|p| world.store().join(&p.folder)).collect();
        // The desktop file may be a package of its own, without a version.
        let package = [&of_file, &of_program]
            .into_iter()
            .flatten()
            .find(|p| p.version.is_some())
            .or(of_file.as_ref())
            .or(of_program.as_ref())
            .cloned();
        let ids = [Some(app.id.as_str()), Some(id), flatpak].into_iter().flatten().map(String::from).collect();
        let programs = program.into_iter().flat_map(|p| [Some(p.into()), p.canonicalize().ok()]).flatten().collect();
        Known { flatpak, package, names, signs: Signs { ids, programs, packages: folders, name: own }, shared }
    }
}

fn from(world: &World, file: &Path, known: &Known, origin: Option<&str>) -> Option<String> {
    let below = |dir: PathBuf| file.starts_with(dir);
    let mine = below(world.home.clone());
    if known.flatpak.is_some() {
        let whom = if mine { ", only for you" } else { "" };
        return Some(format!("Flatpak{}{whom}", origin.map(|o| format!(", {o}")).unwrap_or_default()));
    }
    let real = file.canonicalize().ok()?;
    if real.starts_with(world.store()) {
        let place = match () {
            () if below(world.at("run/current-system")) => ", in the configuration of this computer",
            () if below(world.at("etc/profiles/per-user")) => ", in the configuration of this computer, only for you",
            () if below(world.home.join(".nix-profile")) || below(world.state.join("nix/profile")) => ", in your own profile",
            () if mine => ", linked into your home folder",
            () => "",
        };
        return Some(format!("Nix{place}"));
    }
    match () {
        () if below(world.at("var/lib/snapd")) => Some("Snap".into()),
        () if mine => Some("a desktop file of yours".into()),
        () if below(world.at("usr/local")) => Some("somebody who installed it by hand, for everybody".into()),
        () if below(world.at("usr/share")) => Some("a package of the system".into()),
        () => None,
    }
}

fn runs(world: &World, known: &Known) -> Option<Line> {
    let sum = processes::running(world, &known.signs)?;
    if sum.processes == 0 {
        // A page in a browser that was open already has no process of its own.
        return (!known.shared).then(|| fact("Running", "no"));
    }
    let what = count(sum.processes, "process", "processes");
    let (memory, processor) = (size(sum.memory), time(sum.processor));
    Some(fact("Running", &format!("for {}, {what} with {memory} of memory and {processor} of processor time", time(sum.age))))
}

/// The size of a package. What only this app needs comes a moment later, because everything that is installed has to be looked at for it.
fn room(world: &World, package: &Package, at: usize, out: &Output) {
    let folder = world.store().join(&package.folder);
    let Some(needs) = Packages::ask(world, &[folder], out).and_then(|p| p.with_needs(&package.folder)) else { return };
    let line = |more: &str| vec![fact("Size", &format!("{} with everything it needs{more}", size(needs)))];
    out.append(at, line(""));
    let roots = nix::roots(world);
    let names: Vec<&str> = roots.iter().filter_map(|r| r.file_name()?.to_str()).collect();
    if let Some(alone) = Packages::ask(world, &roots, out).and_then(|p| p.alone(&package.folder, &names)) {
        out.rewrite(at, 1, line(&format!(", {} of it only for this app", size(alone))));
    }
}
