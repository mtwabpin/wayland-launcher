//! `info <app>`: where it comes from, what it starts, what it takes. What isn't known isn't shown. A desktop file can say about itself what it wants, so
//! this tells what it really starts and where it lies.
use crate::look::Look;
use crate::nix::{self, Package, Packages};
use crate::processes::{self, Signs};
use crate::words::{count, cut, fact, size, time};
use crate::world::{World, bytes};
use crate::{flatpak, traces};
use launcher_apps::Details;
use launcher_core::{Block, Line, Output, Tone};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Rows of an app. One can say that it offers thousands of things.
const ROWS: usize = 30;

pub fn show(world: &Arc<World>, app: &Details, out: &Output) {
    out.block(Block::List(app.items.iter().take(ROWS).cloned().collect()));
    let look = &Look::new(world, out);
    let program = look.program(app.command.first().map(String::as_str).unwrap_or_default());
    let known = Known::new(look, app, &program);
    let packed = known.flatpak.map(|id| flatpak::about(look, id, &app.file)).unwrap_or_default();
    let mut facts = vec![];
    let version = packed.version.clone().or(known.package.as_ref().and_then(|p| p.version.clone()));
    facts.extend(version.map(|v| fact("Version", &v)));
    facts.extend(from(world, &app.file, &known, packed.origin.as_deref()).map(|f| fact("From", &f)));
    facts.push(fact("Starts", &app.command.join(" ")));
    if program == Ok(None) {
        facts.push(Line::toned(&format!("{} isn't installed", named(&app.command)), Tone::Warn));
    }
    facts.push(fact("Desktop file", &world.short(&app.file)));
    facts.extend(runs(look, &known));
    // What follows takes longer, so this is on the screen already.
    let at = out.block(Block::Text(facts));
    if let Some(package) = &known.package {
        room(look, package, at);
    }
    if let Some(trace) = packed.folder.and_then(|folder| traces::measure(look, folder)) {
        out.append(at, vec![fact("Size", &format!("{}{}", more(&trace), size(trace.bytes)))]);
    }
    let folders = known.flatpak.map(|id| vec![world.home.join(".var/app").join(id)]).unwrap_or_else(|| traces::find(look, &known.names));
    let label = if known.flatpak.is_some() { "Its own files" } else { "Folder with its name" };
    for folder in folders {
        let Some(trace) = traces::measure(look, folder).filter(|_| !out.stopped()) else { continue };
        out.append(at, vec![fact(label, &format!("{}  ·  {}{}", world.short(&trace.folder), more(&trace), size(trace.bytes)))]);
    }
    look.end();
}

fn more(trace: &traces::Trace) -> &'static str {
    if trace.whole { "" } else { "more than " }
}

/// The program for a sentence of ours. The desktop file says what it is called, and that could be words that go on with the sentence. The line before
/// shows all of it.
fn named(command: &[String]) -> String {
    let program = command.first().map(String::as_str).unwrap_or_default();
    let plain = !program.is_empty() && program.chars().all(|c| c.is_alphanumeric() || c.is_ascii_graphic());
    if plain { format!("The program “{}”", cut(program, 60)) } else { "Its program".into() }
}

/// Whether a program only starts another one in its place, as that of Chrome does, or can't be read. Which one that is stands nowhere for sure.
fn turns(program: &Path) -> bool {
    let start = bytes(program, 1 << 20);
    let has = |words: &[u8]| start.windows(words.len()).any(|w| w == words);
    // Nix also makes small programs for this, and writes into each how to make it again. Those of Snap are all links to the same one.
    start.is_empty() || start.starts_with(b"#!") || program.ends_with("snap") || has(b"makeCWrapper ")
}

struct Known<'a> {
    flatpak: Option<&'a str>,
    /// Where the desktop file really is, when that is known.
    file: Option<PathBuf>,
    /// In the Nix store.
    package: Option<Package>,
    /// What it may be called elsewhere.
    names: Vec<String>,
    signs: Signs,
    /// The program isn't only this app: a browser that shows a single page, a terminal with a program in it, an office with several parts.
    shared: bool,
    /// Nobody knows which file runs when the app does: its program doesn't answer, isn't there any more, or turns into another one.
    unsure: bool,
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
    fn new(look: &Look, app: &'a Details, program: &Result<Option<PathBuf>, ()>) -> Known<'a> {
        let world = look.world;
        let program = program.as_ref().ok().and_then(|p| p.as_deref());
        let flatpak = flatpak::app(look, app, program);
        let id = app.id.strip_suffix(".desktop").unwrap_or(&app.id);
        // "org.mozilla.firefox" is called "firefox" in most places.
        let last = (id.matches('.').count() >= 2).then(|| id.rsplit('.').next().unwrap_or_default());
        let mut names: Vec<String> = [Some(id), last, Some(app.window.as_str())].into_iter().flatten().map(String::from).collect();
        names.retain(|n| !n.is_empty() && n.len() <= 255);
        let own = program.and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        let shared = flatpak.is_some() || !alone(app.command.get(1..).unwrap_or_default(), names.iter().chain(&own));
        let (program, own) = if shared { (None, None) } else { (program, own) };
        names.extend(own.clone());
        let file = look.real(&app.file);
        let real = program.and_then(|p| look.real(p));
        let unsure = real.clone().and_then(|p| look.at(&p.clone(), move |_| turns(&p))).unwrap_or(true);
        let of_file = file.as_ref().and_then(|f| nix::package(world, f));
        let of_program = real.as_ref().and_then(|p| nix::package(world, p));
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
        let programs = program.map(PathBuf::from).into_iter().chain(real).collect();
        Known { flatpak, file, package, names, signs: Signs { ids, programs, packages: folders, name: own }, shared, unsure }
    }
}

fn from(world: &World, file: &Path, known: &Known, origin: Option<&str>) -> Option<String> {
    let below = |dir: PathBuf| file.starts_with(dir);
    let mine = below(world.home.clone());
    if known.flatpak.is_some() {
        let whom = match () {
            () if below(world.data.join("flatpak")) => ", only for you",
            // Not from Flatpak itself: anybody can have written what it is called.
            () if mine => ", started by a desktop file of yours",
            () => "",
        };
        return Some(format!("Flatpak{}{whom}", origin.map(|o| format!(", {o}")).unwrap_or_default()));
    }
    if known.file.as_ref()?.starts_with(world.store()) {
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

fn runs(look: &Look, known: &Known) -> Option<Line> {
    let (world, signs) = (look.world.clone(), known.signs.clone());
    // The kernel answers itself, but it can wait for a process that waits for a disk.
    let sum = look.at(&look.world.at("proc"), move |pulse| processes::running(&world, &signs, pulse))??;
    if sum.processes == 0 {
        // A page in a browser that was open already has no process of its own.
        let answer = if sum.unknown > 0 { "nobody can tell, because a program of yours hides what it is" } else { "no" };
        return (!known.shared && !known.unsure).then(|| fact("Running", answer));
    }
    let what = count(sum.processes, "process", "processes");
    let (memory, processor) = (size(sum.memory), time(sum.processor));
    let how = if sum.by_name { ", found by its name" } else { "" };
    Some(fact("Running", &format!("for {}, {what} with {memory} of memory and {processor} of processor time{how}", time(sum.age))))
}

/// The size of a package. What only this app needs comes a moment later, because everything that is installed has to be looked at for it.
fn room(look: &Look, package: &Package, at: usize) {
    let folder = look.world.store().join(&package.folder);
    let Some(needs) = Packages::ask(look, &[folder], nix::PATIENCE).and_then(|p| p.with_needs(&package.folder)) else { return };
    let line = |more: &str| vec![fact("Size", &format!("{} with everything it needs{more}", size(needs)))];
    look.out.append(at, line(""));
    let roots = nix::roots(look);
    let names: Vec<&str> = roots.iter().filter_map(|r| r.file_name()?.to_str()).collect();
    if let Some(alone) = Packages::ask(look, &roots, nix::LONG).and_then(|p| p.alone(&package.folder, &names)) {
        look.out.rewrite(at, 1, line(&format!(", {} of it only for this app", size(alone))));
    }
}
