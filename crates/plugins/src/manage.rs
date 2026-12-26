//! The command `plugin`: see what is installed, agree to permissions, switch on and off, get another one or make a new one.
use crate::host::{Host, Plugin, Status};
use crate::{ask, catalogue, files, keys, manifest, templates};
use launcher_core::entry::clean;
use launcher_core::{Block, Call, CommandInfo, Line, Output, Span, Tone};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

pub const COMMAND: &str = "plugin";

pub fn info() -> CommandInfo {
    CommandInfo {
        name: COMMAND.into(),
        usage:
            "[list | get | update | info | allow | deny | enable | disable | set | secret | log | new | add | remove | forget | reload] \
                [<plugin>]"
                .into(),
        about: "Plugins: what they may do, and getting more".into(),
    }
}

pub fn run(host: &Arc<Host>, call: &Call, out: &Output) -> Result<(), String> {
    let args: Vec<&str> = call.args.iter().map(String::as_str).collect();
    let (what, rest) = args.split_first().map_or(("list", &[][..]), |(w, r)| (*w, r));
    let find = || {
        let id = rest.first().ok_or_else(|| format!("which plugin? Type “plugin {what} <plugin>”"))?;
        host.fresh(id)?.ok_or_else(|| match catalogue::knows(id) {
            true => format!("“{id}” isn't installed. Type “plugin get {id}” first"),
            false => format!("there is no plugin “{id}”. “plugin” shows what is installed"),
        })
    };
    let more = rest.get(1..).unwrap_or_default();
    match what {
        "list" => list(host, out),
        "info" => match rest.first().and_then(|id| host.offer(id)) {
            Some(p) => show(host, &p, out),
            None => match rest.first().filter(|id| host.plugin(id).is_none()).and_then(|id| catalogue::about(host, id, out)) {
                Some(done) => done,
                None => show(host, &*find()?, out),
            },
        },
        "get" => catalogue::get(host, rest, call.activation.press, out),
        "update" => catalogue::update(host, rest, call.activation.press, out),
        "allow" => allow(host, &*find()?, more, out),
        "deny" => deny(host, &*find()?, more, out),
        "enable" | "disable" => {
            let (p, on) = (find()?, what == "enable");
            if on && matches!(p.status(), Status::Asks(_) | Status::Broken(_)) {
                return p.ready().map(drop);
            }
            host.decide(&p, |c| (c.on, c.paused, c.failures) = (on, false, 0))?;
            refresh(host);
            out.text(&format!("{} is switched {}", p.name(), if on { "on" } else { "off" }));
            Ok(())
        }
        "secret" => keys::command(host, &find()?, more, call.activation.press, out),
        "set" => set(host, &*find()?, more, out),
        "log" => {
            let p = find()?;
            let lines = host.db.notes(&p.id, 200);
            if lines.is_empty() {
                out.dim(&format!("Nothing yet from {}", p.name()));
                return Ok(());
            }
            let line = |(at, text): (i64, String)| {
                let time = crate::time::format(at as f64, "%m-%d %H:%M:%S  ", None).unwrap_or_default();
                let mut l = Line::toned(&time, Tone::Dim);
                l.0.extend(Line::plain(&text).0);
                l
            };
            out.block(Block::Output(lines.into_iter().map(line).collect()));
            Ok(())
        }
        "new" => new(host, rest, out),
        "add" => add(host, rest, call.activation.press, out),
        "remove" => remove(host, &*find()?, more, out),
        "forget" => forget(host, rest, out),
        "reload" => {
            host.reload();
            refresh(host);
            list(host, out)
        }
        // "plugin weather" is short for "plugin info weather".
        id if host.plugin(id).is_some() => show(host, &*host.plugin(id).expect("just seen"), out),
        _ => Err(format!(
            "“plugin {}” isn't known. There are: {}",
            clean(what),
            info().usage.split(']').next().unwrap_or_default().trim_start_matches('[')
        )),
    }
}

/// The list of commands may have changed.
pub fn refresh(host: &Host) {
    if let Some(e) = host.engine().upgrade() {
        e.refresh_commands();
    }
}

fn state(p: &Plugin) -> &'static str {
    match p.status() {
        Status::On => "on",
        Status::Off => "off",
        Status::Asks(_) => "asks for permission",
        Status::Paused => "paused",
        Status::Broken(_) => "broken",
    }
}

fn list(host: &Host, out: &Output) -> Result<(), String> {
    let all = host.plugins();
    if !all.is_empty() {
        table(&all, out);
    }
    let more: Vec<Line> = host
        .available()
        .iter()
        .map(|p| {
            let about = p.manifest.as_ref().map_or("", |m| &m.about);
            Line(vec![span(format!("plugin add {}", p.id), Tone::Accent), span(format!("  {about}"), Tone::Dim)])
        })
        .collect();
    if !more.is_empty() {
        out.block(Block::Text([vec![Line::plain("These come with the launcher:")], more].concat()));
    } else if all.is_empty() {
        out.text("No plugins yet. “plugin new hello” makes one to start from.");
    }
    out.dim("“plugin get” shows more that you can have");
    Ok(())
}

fn table(all: &[Arc<Plugin>], out: &Output) {
    let row = |p: &Arc<Plugin>| {
        let (version, about) = p.manifest.as_ref().map_or(("", p.error.as_str()), |m| (&m.version, &m.about));
        vec![p.id.clone(), p.name().into(), version.into(), state(p).into(), clean(about)]
    };
    let head = ["Plugin", "Name", "Version", "State", "About"].map(String::from).into();
    out.block(Block::Table { head, rows: all.iter().map(row).collect() });
}

fn span(text: impl Into<String>, tone: Tone) -> Span {
    Span { text: clean(&text.into()), tone, bold: false }
}

/// "Notes  1.0.0  asks for permission"
fn title(p: &Plugin, m: &manifest::Manifest) -> Line {
    Line(vec![Span { bold: true, ..span(&m.name, Tone::Normal) }, span(format!("  {}  {}", m.version, state(p)), Tone::Dim)])
}

/// "Notes is on and may use: Search"
pub fn may(p: &Plugin) -> String {
    let (choice, wants) = (p.choice(), p.manifest.as_ref().map(|m| m.permissions.wants()).unwrap_or_default());
    let on: Vec<&str> = wants.iter().filter(|w| choice.allowed.contains(w.id)).map(|w| w.title).collect();
    if on.is_empty() { format!("{} is on", p.name()) } else { format!("{} is on and may use: {}", p.name(), on.join(", ")) }
}

fn show(host: &Host, p: &Plugin, out: &Output) -> Result<(), String> {
    let Some(m) = &p.manifest else { return Err(format!("{}: {}", p.folder.display(), p.error)) };
    let choice = p.choice();
    let mut l = vec![title(p, m), Line::plain(&m.about)];
    l.extend(words(host, p, m));
    l.extend(m.timers.iter().map(|t| Line::toned(&format!("Runs {}", t.when), Tone::Dim)));
    let wants = m.permissions.wants();
    if wants.is_empty() {
        l.push(Line::toned("Needs no permissions", Tone::Good));
    }
    for w in wants {
        let on = choice.on && choice.allowed.contains(w.id) && choice.agreed.is_some();
        let mark = if on { span("allowed  ", Tone::Good) } else { span("not allowed  ", Tone::Warn) };
        l.push(Line(vec![span(format!("{}  ", w.title), Tone::Normal), mark, span(w.text(), Tone::Dim)]));
        l.extend(w.warning.map(|t| Line::toned(&format!("  {t}"), Tone::Error)));
        if w.id == "files" {
            l.extend(choice.folders.iter().map(|f| Line::toned(&format!("  {}", f.display()), Tone::Dim)));
        }
    }
    let settings = host.settings(p);
    for s in &m.settings {
        let choices = if s.choices.is_empty() { String::new() } else { format!(" ({})", s.choices.join(", ")) };
        let value = settings[&s.name].as_str().map_or_else(|| settings[&s.name].to_string(), String::from);
        l.push(Line(vec![
            span(format!("{} = {value}", s.name), Tone::Normal),
            span(format!("  {}{choices} {}", s.label, s.about), Tone::Dim),
        ]));
    }
    l.extend(keys::state(host, p));
    l.extend(catalogue::origin(host, p));
    l.push(Line::toned(&p.folder.display().to_string(), Tone::Dim));
    match p.status() {
        Status::Asks(_) if host.plugin(&p.id).is_none() => {
            l.push(Line::toned(&format!("It comes with the launcher and isn't added yet. Type “plugin add {}”", p.id), Tone::Accent));
        }
        Status::Asks(_) => {
            l.extend(p.leftover().map(|t| Line::toned(&t, Tone::Warn)));
            l.push(Line::toned(&hint(p, m), Tone::Accent));
        }
        Status::Off | Status::Paused => l.push(Line::toned(&format!("Type “plugin enable {}” to switch it on", p.id), Tone::Accent)),
        _ => l.extend(host.unfit(p).map(|t| Line::toned(&t, Tone::Warn))),
    }
    out.block(Block::Text(l));
    Ok(())
}

/// The words that the prompt hands to this plugin.
pub fn words(host: &Host, p: &Plugin, m: &manifest::Manifest) -> Vec<Line> {
    let command = |c: &manifest::Command| {
        Line(vec![span(format!("{} {}", c.name, c.usage), Tone::Accent), span(format!("  {}", c.about), Tone::Dim)])
    };
    let mut all: Vec<Line> = m.commands.iter().map(command).chain(taken(host, p, m)).collect();
    if let Some(k) = &m.kolahal {
        all.push(Line::toned(&k.origin(), Tone::Dim));
    }
    all
}

/// Those of its words that do something else when the user types them: everything of the launcher comes before the plugins.
fn taken(host: &Host, p: &Plugin, m: &manifest::Manifest) -> Vec<Line> {
    let Some(engine) = host.engine().upgrade() else { return vec![] };
    let line = |c: &manifest::Command| {
        let whose = match engine.runs(&c.name) {
            Some(crate::ID) => format!("“{}”", host.by_command(&c.name).filter(|o| o.id != p.id)?.name()),
            Some(_) => "the launcher".into(),
            None => return None,
        };
        let other = if m.kolahal.is_some() { format!(". “gui {}” opens the plugin", p.id) } else { String::new() };
        Some(Line::toned(&format!("“{}” is a command of {whose}, which comes first{other}", c.name), Tone::Warn))
    };
    m.commands.iter().filter_map(line).collect()
}

fn hint(p: &Plugin, m: &manifest::Manifest) -> String {
    let mut text = format!("Type “plugin allow {}” to agree", p.id);
    if m.permissions.files.is_some() {
        text += &format!(", and “plugin allow {} files <folder>” for each folder it may use", p.id);
    }
    text
}

/// `plugin allow weather`: agree to all it asks for, except programs and what was switched off before, which have to be named.
/// `plugin allow weather internet`: only this one. `plugin allow notes files ~/notes`: with a folder.
fn allow(host: &Host, p: &Plugin, which: &[&str], out: &Output) -> Result<(), String> {
    let Some(m) = &p.manifest else { return p.ready().map(drop) };
    let wants = m.permissions.wants();
    let mut folder = None;
    // Folders that were given for reading don't count when it wants to write.
    let before = p.choice();
    let nowhere = before.folders.is_empty() || m.permissions.new_since(before.agreed.as_ref()).contains(&"files");
    let all: Vec<&str> = match which {
        [] => wants.iter().map(|w| w.id).filter(|id| *id != "exec" && !(*id == "files" && nowhere)).collect(),
        ["files", path] => {
            folder = Some(files::check_choice(&host.user, &home(path), &host.taken(), m.permissions.writes())?);
            vec!["files"]
        }
        ids if ids.contains(&"files") && nowhere => {
            return Err(format!("which folder may {} use? Type “plugin allow {} files <folder>”", p.name(), p.id));
        }
        ids => ids.to_vec(),
    };
    if let Some(bad) = all.iter().find(|id| !wants.iter().any(|w| w.id == **id)) {
        let names: Vec<&str> = wants.iter().map(|w| w.id).collect();
        let names = if names.is_empty() { "nothing".into() } else { names.join(", ") };
        return Err(format!("{} doesn't ask for “{}”. It asks for: {names}", p.name(), clean(bad)));
    }
    let (leftover, mut stay) = (p.leftover(), vec![]);
    host.decide(p, |c| {
        // Without names it means what the plugin wants, but nobody switches something on again that way without noticing.
        let off = c.left_off();
        let (kept, ids): (Vec<&str>, Vec<&str>) = all.iter().copied().partition(|id| which.is_empty() && off.contains(*id));
        stay = kept;
        // What an update added and the user doesn't name here stays off, also when a smaller part of it was on before.
        let new = m.permissions.new_since(c.agreed.as_ref());
        let before = c.allowed.iter().filter(|id| !new.contains(&id.as_str())).cloned();
        let allowed = before.chain(ids.iter().map(|id| id.to_string())).collect();
        if new.contains(&"files") {
            c.folders.clear();
        }
        c.decide(&m.permissions, allowed);
        if let Some(new) = folder {
            // One that isn't allowed any more has kept it from running.
            c.folders.retain(|f| *f != new && host.user.fit(&files::existing(f), m.permissions.writes()).is_ok());
            c.folders.push(new);
        }
    })?;
    refresh(host);
    let now = host.plugin(&p.id).ok_or("the plugin is gone")?;
    let (choice, mut l) = (now.choice(), vec![Line::plain(&may(&now))]);
    l.extend(now.manifest.iter().flat_map(|m| taken(host, &now, m)));
    l.extend(leftover.map(|t| Line::toned(&t, Tone::Warn)));
    // What exactly, because plugin.toml can have changed since the user read it.
    for w in wants.iter().filter(|w| choice.allowed.contains(w.id)) {
        let folders: Vec<_> = choice.folders.iter().map(|f| f.display().to_string()).collect();
        let detail = if w.id == "files" { w.detail.replace("the folders you choose", &folders.join(", ")) } else { w.detail.clone() };
        l.push(Line::toned(&format!("{}: {detail}", w.title), Tone::Dim));
    }
    for w in wants.iter().filter(|w| !choice.allowed.contains(w.id)) {
        let more = if w.id == "files" { " <folder>" } else { "" };
        let how =
            if stay.contains(&w.id) { " stays off, because you switched it off".into() } else { format!(" is still off: {}", w.detail) };
        l.push(Line::toned(&format!("{}{how}. Type “plugin allow {} {}{more}” to allow it", w.title, p.id, w.id), Tone::Warn));
        l.extend(w.warning.as_ref().map(|t| Line::toned(t, Tone::Error)));
    }
    out.block(Block::Text(l));
    Ok(())
}

fn deny(host: &Host, p: &Plugin, which: &[&str], out: &Output) -> Result<(), String> {
    if let Some(bad) = which.iter().find(|id| !crate::permissions::IDS.contains(id)) {
        return Err(format!("there is no permission “{}”. There are: {}", clean(bad), crate::permissions::IDS.join(", ")));
    }
    host.decide(p, |c| {
        c.allowed.retain(|id| !which.is_empty() && !which.contains(&id.as_str()));
        if which.is_empty() || which.contains(&"files") {
            c.folders.clear();
        }
        // Also what nobody has asked for yet: the user has said no to it.
        let all = p.manifest.iter().flat_map(|m| m.permissions.wants()).map(|w| w.id).filter(|_| which.is_empty());
        c.off = c.left_off();
        c.off.extend(all.chain(which.iter().copied()).map(String::from));
    })?;
    host.reload(); // Another plugin may lie in a folder that is free now.
    refresh(host);
    out.text(&match which.is_empty() {
        true => format!("{} has no permissions any more", p.name()),
        false => format!("Switched off for {}: {}", p.name(), which.join(", ")),
    });
    Ok(())
}

fn set(host: &Host, p: &Plugin, args: &[&str], out: &Output) -> Result<(), String> {
    let all = p.manifest.as_ref().map(|m| m.settings.as_slice()).unwrap_or_default();
    let names = || all.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ");
    let (name, value) = args.split_first().ok_or_else(|| format!("type “plugin set {} <setting> <value>”. It has: {}", p.id, names()))?;
    let s = all
        .iter()
        .find(|s| s.name == *name)
        .ok_or_else(|| format!("{} has no setting “{}”. It has: {}", p.name(), clean(name), names()))?;
    if p.choice().agreed.is_none() {
        return p.ready().map(drop); // Until then nobody knows whose settings these are.
    }
    let text = value.join(" ");
    let value = match &s.default {
        Value::Bool(_) => match text.as_str() {
            "true" | "on" | "yes" => true.into(),
            "false" | "off" | "no" => false.into(),
            _ => return Err(format!("{name} is on or off")),
        },
        Value::Number(_) => {
            let n = text.parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(|| format!("{name} is a number"))?;
            if n.fract() == 0.0 && n.abs() < 9e15 { Value::from(n as i64) } else { Value::from(n) }
        }
        _ => Value::from(text),
    };
    if !s.choices.is_empty() && !s.choices.iter().any(|c| value == c.as_str()) {
        return Err(format!("{name} is one of: {}", s.choices.join(", ")));
    }
    host.db.set_setting(&p.id, &s.name, &value)?;
    host.drop_waiting(Some(&p.id));
    out.text(&format!("{} = {}", s.name, value.as_str().map_or_else(|| value.to_string(), String::from)));
    Ok(())
}

pub fn home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/").or((path == "~").then_some("")), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(path),
    }
}

/// `plugin new hello`, `plugin new hello js`, `plugin new hello lua ~/code/hello`
fn new(host: &Host, args: &[&str], out: &Output) -> Result<(), String> {
    let (id, rest) = args.split_first().ok_or("what is it called? Type “plugin new hello” or “plugin new hello js”")?;
    if !manifest::is_word(id) {
        return Err("a plugin's id has small letters, digits and -, and starts with a letter: “rain-radar”".into());
    }
    if let Some(why) = host.reserved(id) {
        return Err(why);
    }
    let (js, rest) = match rest {
        ["lua", rest @ ..] => (false, rest),
        ["js" | "javascript", rest @ ..] => (true, rest),
        rest => (false, rest),
    };
    if host.plugin(id).is_some() {
        return Err(format!("there is a plugin “{id}” already"));
    }
    let folder = match rest {
        [] => host.folder.join(id),
        [path] => home(path),
        _ => return Err("type “plugin new hello js ~/code/hello”: id, language, folder".into()),
    };
    if !folder.is_absolute() {
        return Err("write the whole path of the folder, from / or ~".into());
    }
    let fail = |e: std::io::Error| format!("{}: {e}", folder.display());
    if folder.exists() && std::fs::read_dir(&folder).map_err(fail)?.next().is_some() {
        return Err(format!("{} exists and isn't empty", folder.display()));
    }
    if let Some(why) = host.reached(&files::existing(&folder)) {
        return Err(why);
    }
    std::fs::create_dir_all(&folder).map_err(fail)?;
    for (name, text) in templates::files(id, js) {
        std::fs::write(folder.join(name), text).map_err(fail)?;
    }
    if !rest.is_empty() {
        host.db.link(&folder.canonicalize().map_err(fail)?, id)?;
    }
    host.reload();
    let p = host.plugin(id).ok_or("the new plugin can't be read")?;
    if let Status::Broken(why) = p.status() {
        return Err(why);
    }
    // The user made it themselves, and it asks for nothing yet.
    let wants = p.manifest.as_ref().map(|m| m.permissions.clone());
    host.decide(&p, |c| (c.on, c.agreed) = (true, wants))?;
    refresh(host);
    out.text(&format!("Made {}. Type “{id}” to run it. Changes work as soon as you save them.", folder.display()));
    Ok(())
}

/// Use a plugin that comes with the launcher, or one from where somebody is working on it.
fn add(host: &Host, args: &[&str], press: u64, out: &Output) -> Result<(), String> {
    let name = args
        .first()
        .ok_or("which one? Type “plugin add todo” for one that comes with the launcher, or “plugin add ~/code/hello” for a folder")?;
    let (folder, link) = match host.official(name) {
        Some(folder) => (folder, PathBuf::from(name)),
        None => {
            let path = home(name);
            if !path.is_absolute() {
                return Err(format!(
                    "no plugin “{}” comes with the launcher. For your own, write the whole path of its folder, from / or ~",
                    clean(name)
                ));
            }
            let folder = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
            (folder.clone(), folder)
        }
    };
    let m = crate::kolahal::manifest(&files::Held::open(&folder)?, &folder.file_name().unwrap_or_default().to_string_lossy())?;
    // Whoever adds “weather” wants to see the weather.
    let after = m.commands.iter().find(|c| c.name == m.id && host.official(name).is_some()).map(|c| c.name.as_str());
    if let Some(p) = host.plugin(&m.id).filter(|p| p.folder == folder && matches!(p.status(), Status::Asks(_))) {
        out.block(Block::Text(vec![title(&p, &m)]));
        ask::show(host, &p, after, press, out); // Copied into the launcher's folder, or “Not now” before.
        return Ok(());
    }
    if let Some(p) = host.plugin(&m.id) {
        return Err(format!(
            "there is a plugin “{}” already, in {}. Type “plugin remove {} yes” if you don't need it any more",
            m.id,
            p.folder.display(),
            m.id
        ));
    }
    if link.is_absolute()
        && let Some(why) = host.reserved(&m.id).or_else(|| host.reached(&folder))
    {
        return Err(why);
    }
    host.db.link(&link, &m.id)?;
    host.reload();
    refresh(host);
    added(host, &*host.plugin(&m.id).ok_or("the plugin can't be read")?, after, press, out)
}

/// A new plugin is there: what it is, and the question whether it may do what it wants. `after`: the line to run after a yes.
pub fn added(host: &Host, p: &Plugin, after: Option<&str>, press: u64, out: &Output) -> Result<(), String> {
    let asks = matches!(p.status(), Status::Asks(_));
    match &p.manifest {
        // The page says the rest.
        Some(m) if asks && host.engine().upgrade().is_some_and(|e| e.visible()) => drop(out.block(Block::Text(vec![title(p, m)]))),
        _ => show(host, p, out)?,
    }
    if asks {
        ask::show(host, p, after, press, out);
    }
    Ok(())
}

/// Nothing went wrong, but nothing is done either.
fn ask_first(out: &Output, text: &str) -> Result<(), String> {
    out.block(Block::Text(vec![Line::toned(text, Tone::Warn)]));
    Ok(())
}

/// Delete what is left of a plugin, so that the next one with this id starts from nothing.
fn forget(host: &Host, args: &[&str], out: &Output) -> Result<(), String> {
    let id = args.first().ok_or("which plugin? Type “plugin forget <plugin>”")?;
    if args.get(1) != Some(&"yes") {
        return ask_first(
            out,
            &format!(
                "This deletes everything that “{0}” stored, its settings and what you allowed. Type “plugin forget {0} yes” if you want that",
                clean(id)
            ),
        );
    }
    let left = host.forget(id)?;
    catalogue::forget(host, id)?;
    host.reload();
    refresh(host);
    match left {
        None => out.text(&format!("Nothing is left of what “{}” stored", clean(id))),
        Some(keys) => {
            out.block(Block::Text(vec![Line::toned(&format!("All that “{}” stored is gone, but {keys}", clean(id)), Tone::Warn)]));
        }
    }
    Ok(())
}

fn remove(host: &Host, p: &Plugin, args: &[&str], out: &Output) -> Result<(), String> {
    if args != ["yes"] {
        let what = if !p.place.as_os_str().is_empty() {
            "This forgets what it stored; its folder stays."
        } else {
            "This deletes its folder and what it stored."
        };
        return ask_first(out, &format!("{what} Type “plugin remove {} yes” if you want that", p.id));
    }
    // First what it stored. As long as that is there, the plugin is too, and the user can try again.
    let left = host.forget(&p.id)?;
    host.db.sync()?; // Or after a power cut its folder could be gone, and all of this still there.
    let gone = if !p.place.as_os_str().is_empty() {
        host.db.unlink(&p.place)
    } else {
        // Its own folder and nothing else, even if somebody put a link there.
        let link = p.folder.is_symlink();
        let gone = match link {
            true => std::fs::remove_file(&p.folder).map_err(|e| format!("{}: {e}", p.folder.display())),
            false => catalogue::remove(host, p),
        };
        gone.and_then(|()| catalogue::forget(host, &p.id))
    };
    host.reload();
    refresh(host);
    gone?;
    match left {
        None => out.text(&format!("{} is gone", p.name())),
        Some(keys) => {
            out.block(Block::Text(vec![Line::toned(&format!("{} is gone, but {keys}", p.name()), Tone::Warn)]));
        }
    }
    Ok(())
}
