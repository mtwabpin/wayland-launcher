//! The question whether a plugin may have what it asks for, as a page of the launcher itself. Nothing on it comes from the plugin's
//! code; its name and its reasons come from plugin.toml.
use crate::db::Choice;
use crate::host::{Host, Plugin};
use crate::manage;
use crate::manifest::{Manifest, Permissions};
use crate::{files, keys};
use launcher_core::entry::clean;
use launcher_core::page::{Body, Button, Card, Field, Input, Page};
use launcher_core::{Activation, Line, Output, PageEvent, Source, Tone};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The only page the window believes. See `page` for what plugins get.
pub const BY: &str = "Permissions";
const FORM: &str = "permissions";
const FOLDER: &str = "folder";

#[derive(Clone)]
pub struct Question {
    pub plugin: String,
    shown: Shown,
    /// The line to run once the user agreed.
    pub line: Option<String>,
    /// It came from a line that must not reach the disk, so nothing that follows from it may.
    private: bool,
}

/// What the page says. The user agrees to exactly this, and not to what is there by then.
#[derive(Clone, PartialEq)]
struct Shown {
    folder: PathBuf,
    stamp: String,
    permissions: Permissions,
    leftover: Option<String>,
}

fn shown(p: &Plugin) -> Option<Shown> {
    let permissions = p.manifest.as_ref()?.permissions.clone();
    Some(Shown { folder: p.folder.clone(), stamp: p.stamp.clone(), permissions, leftover: p.leftover() })
}

/// `line`: runs once the user agreed. `press`: of the user, see `Activation`. `out`: of the line that asks.
pub fn show(host: &Host, p: &Plugin, line: Option<&str>, press: u64, out: &Output) {
    // The space in front says that it stays private, as it did the first time.
    let line = line.map(|l| if out.private() { format!(" {l}") } else { l.into() });
    show_with(host, p, line, press, out.private(), None);
}

fn show_with(host: &Host, p: &Plugin, line: Option<String>, press: u64, private: bool, problem: Option<&str>) {
    if let Some(shown) = shown(p) {
        let id = host.ask(Question { plugin: p.id.clone(), shown, line, private });
        page(host, p, id, press, problem);
    } else if problem.is_some() {
        crate::background::tell(host, p, "it asked for permission", format!("{}: {}", p.name(), p.error));
    }
}

/// One switch for each permission that this manifest asks for. `choice`: what the user has decided about the plugin until now.
pub fn fields(m: &Manifest, choice: &Choice) -> Vec<Field> {
    let new = choice.agreed.as_ref().map(|old| m.permissions.more_than(old));
    let mut fields = vec![];
    for w in m.permissions.wants() {
        let is_new = new.as_ref().is_some_and(|n| n.contains(&w.id));
        // Programs have to be switched on by hand. What the user switched off before stays off, also when the plugin wants more of it now.
        let asked = choice.agreed.as_ref().is_some_and(|old| old.wants().iter().any(|o| o.id == w.id));
        let on = (!asked || choice.allowed.contains(w.id)) && !(w.id == "exec" && (!asked || is_new));
        fields.push(Field {
            id: w.id.into(),
            label: if is_new { format!("{} (new)", w.title) } else { w.title.into() },
            // Said in words too, or nobody would know later why something doesn't work.
            help: if asked && !choice.allowed.contains(w.id) {
                format!("You switched this off. {}", clean(&w.text()))
            } else {
                clean(&w.text())
            },
            warn: w.warning.unwrap_or_default(),
            input: Input::Switch(on),
        });
        if w.id == "files" {
            let folder = choice.folders.first().map(|f| f.display().to_string()).unwrap_or_default();
            let help = "It sees this folder and everything in it, and nothing else".into();
            fields.push(Field { id: FOLDER.into(), label: "Folder".into(), help, warn: String::new(), input: Input::Folder(folder) });
        }
    }
    fields
}

fn page(host: &Host, p: &Plugin, id: u64, press: u64, problem: Option<&str>) {
    let (Some(m), Some(engine)) = (&p.manifest, host.engine().upgrade()) else { return };
    let choice = p.choice();
    let new = choice.agreed.as_ref().map(|old| m.permissions.more_than(old));
    let fields = fields(m, &choice);
    let mut text = vec![];
    if let Some(problem) = problem {
        text.push(Line::toned(problem, Tone::Error));
    }
    text.push(Line::plain(match (&new, fields.is_empty()) {
        (Some(_), _) => "This plugin has changed and wants more than you agreed to.",
        (None, true) => "This plugin asks for nothing special. It can only show things and remember its own data.",
        (None, false) => "This plugin runs in a sandbox. It gets only what you switch on here.",
    }));
    text.extend(p.leftover().map(|t| Line::toned(&t, Tone::Warn)));
    text.extend(manage::words(host, p, m));
    let from = if p.shipped { "comes with the launcher".into() } else { format!("from {}", p.folder.display()) };
    text.push(Line::toned(&format!("{} {}, {from}", p.id, m.version), Tone::Dim));
    let card = |id: &str, body| Card { id: id.into(), title: String::new(), column: 0, body };
    let page = Page {
        id,
        press,
        by: BY.into(),
        title: format!("Allow {}?", m.name),
        columns: 1,
        cards: vec![card("about", Body::Text(text)), card(FORM, Body::Form { fields, submit: "Allow".into() })],
        buttons: vec![Button { id: "later".into(), label: "Not now".into(), tone: Tone::Normal }],
        ..Page::default()
    };
    engine.page(crate::ID, page);
}

pub fn event(host: &Host, id: u64, question: &Question, event: PageEvent, activation: &Activation) {
    match event {
        PageEvent::Closed => host.forget_page(id),
        PageEvent::Submit { card, values } if card == FORM => {
            if host.plugin(&question.plugin).is_none_or(|p| !p.there()) {
                host.reload();
                manage::refresh(host);
            }
            let Some(p) = host.plugin(&question.plugin) else { return crate::page::close(host, id) };
            // `decide` makes sure that this is still the plugin when the answer counts.
            if shown(&p).as_ref() != Some(&question.shown) {
                crate::page::close(host, id);
                // Perhaps another session has agreed to one with the same id, and the list says already what became of this one.
                let gone = host.plugins().into_iter().find(|o| o.folder == question.shown.folder && o.manifest.is_none());
                let why = gone.map(|o| crate::plugins::sentence(o.error.clone()));
                return show_with(
                    host,
                    &p,
                    question.line.clone(),
                    activation.press,
                    question.private,
                    Some(why.as_deref().unwrap_or("The plugin changed while you were reading. Please look again.")),
                );
            }
            match agree(host, &p, &values) {
                Err(problem) => page(host, &p, id, activation.press, Some(&problem)),
                Ok(()) => {
                    crate::page::close(host, id);
                    let Some(engine) = host.engine().upgrade() else { return };
                    if let Some(p) = host.plugin(&p.id) {
                        let source = Source::Plugin { id: p.id.clone(), why: "you agreed".into() };
                        let out = if question.private { engine.private_entry(p.name(), source) } else { engine.entry(p.name(), source) };
                        out.text(&manage::may(&p));
                        if !keys::missing(&p).is_empty() {
                            out.text(&format!("It needs a key that only you have. Type “plugin secret {}”", p.id));
                        }
                        engine.finish(&out, Ok(()));
                    }
                    if let Some(line) = &question.line {
                        engine.submit_with(line, activation.clone());
                    }
                }
            }
        }
        PageEvent::Button(b) if b == "later" => crate::page::close(host, id),
        _ => {}
    }
}

/// What the user decided with these `fields`. An error is for them: they stay on the page. It looks at folders on the disk.
pub fn answer(host: &Host, m: &Manifest, values: &BTreeMap<String, Value>, old: &Choice) -> Result<Choice, String> {
    Ok(agreed(host, m, values, &folders(host, m, values)?, old))
}

fn on(values: &BTreeMap<String, Value>, id: &str) -> bool {
    values.get(id) == Some(&Value::Bool(true))
}

fn folders(host: &Host, m: &Manifest, values: &BTreeMap<String, Value>) -> Result<Vec<PathBuf>, String> {
    if !on(values, "files") {
        return Ok(vec![]);
    }
    let folder = values.get(FOLDER).and_then(Value::as_str).unwrap_or_default();
    if folder.is_empty() {
        return Err("Choose the folder it may use, or switch Files off".into());
    }
    Ok(vec![files::check_choice(&host.user, &manage::home(folder), &host.taken(), m.permissions.writes())?])
}

fn agreed(host: &Host, m: &Manifest, values: &BTreeMap<String, Value>, folders: &[PathBuf], old: &Choice) -> Choice {
    let mut c = old.clone();
    let new = m.permissions.new_since(c.agreed.as_ref());
    c.allowed = m.permissions.wants().iter().map(|w| w.id).filter(|id| on(values, id)).map(String::from).collect();
    (c.on, c.paused, c.failures, c.agreed) = (true, false, 0, Some(m.permissions.clone()));
    // The folders after the first were given with a command; they stay as long as files are allowed and it can do no more with them.
    let fits = |f: &&PathBuf| host.user.fit(&files::existing(f), m.permissions.writes()).is_ok();
    let more = c.folders.iter().skip(1).filter(|f| !new.contains(&"files") && !folders.contains(f)).filter(fits).cloned();
    c.folders = if folders.is_empty() { vec![] } else { folders.iter().cloned().chain(more).collect() };
    c
}

fn agree(host: &Host, p: &Plugin, values: &BTreeMap<String, Value>) -> Result<(), String> {
    let Some(m) = &p.manifest else { return Err(p.error.clone()) };
    let folders = folders(host, m, values)?;
    host.decide(p, |c| *c = agreed(host, m, values, &folders, c))?;
    manage::refresh(host);
    Ok(())
}
