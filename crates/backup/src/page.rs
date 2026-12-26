//! The two pages: how backups are made, and what one of them would bring back. Only how they look; what happens on them is in `lib.rs`.
use crate::make::{self, LEFT_OUT, TYPED, WRITTEN, size, time};
use crate::record::{Made, Record};
use crate::restore::Opened;
use crate::undo::{Last, UNDO};
use launcher_core::config::{self, Every};
use launcher_core::entry::clean;
pub use launcher_core::page::Page;
use launcher_core::page::{Body, Button, Card, Field, Input, Row};
use launcher_core::{Line, Tone, paths, saved};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const SETTINGS: &str = "settings";
pub const FILE: &str = "file";
pub const PIECES: &str = "pieces";
pub const FILES: &str = "files";
const DAY: &str = "%-d %B %Y, %H:%M";
/// More nobody looks through.
const ROWS: usize = 50;
/// So many letters fit into a row.
const WIDE: usize = 100;

fn card(id: &str, title: &str, body: Body) -> Card {
    Card { id: id.into(), title: title.into(), column: 0, body }
}
fn button(id: &str, label: &str, tone: Tone) -> Button {
    Button { id: id.into(), label: label.into(), tone }
}
fn field(id: &str, label: &str, help: &str, input: Input) -> Field {
    Field { id: id.into(), label: label.into(), help: help.into(), warn: String::new(), input }
}

pub fn word(every: Every) -> &'static str {
    match every {
        Every::Off => "off",
        Every::Daily => "daily",
        Every::Weekly => "weekly",
    }
}

/// Backups in the folder, the newest first: those that were made here, and others that have such a name.
pub fn list(record: &Record, folder: Option<&Path>) -> Vec<Made> {
    let mut all: Vec<Made> = record.made.iter().filter(|m| m.path().is_file()).cloned().collect();
    let names = folder.and_then(|f| f.read_dir().ok()).into_iter().flatten().flatten().take(10_000);
    for entry in names {
        let (name, path) = (entry.file_name().to_string_lossy().into_owned(), entry.path());
        let such = name.starts_with(&format!("{}-backup-", launcher_core::NAME)) && name.ends_with(make::ENDING);
        if such
            && !all.iter().any(|m| m.path() == path)
            && let Some(meta) = entry.metadata().ok().filter(|m| m.is_file())
        {
            let changed = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
            all.push(Made {
                folder: folder.unwrap_or(&path).into(),
                name,
                at: changed.as_millis() as i64,
                size: meta.len(),
                log: true,
                whole: true,
                ..Made::default()
            });
        }
    }
    all.sort_by_key(|m| std::cmp::Reverse(m.at));
    all.truncate(ROWS);
    all
}

/// What the main page says besides the settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Say(pub Vec<(String, Tone)>);

pub fn main(id: u64, press: u64, config: &config::Backup, record: &Record, folder: Option<&Path>, undo: bool, say: &Say) -> Page {
    let mut about: Vec<Line> = say.0.iter().map(|(text, tone)| Line::toned(text, *tone)).collect();
    let whole = record.made.iter().find(|m| m.whole);
    about.push(Line::plain(&match whole {
        Some(m) => format!("The last backup is from {}, {}.", time(m.at, DAY), size(m.size)),
        None => "There is no backup yet.".into(),
    }));
    if !record.problem.is_empty() {
        about.push(Line::toned(&format!("The last one by itself didn't work: {}", record.problem), Tone::Warn));
    }
    about.push(Line::toned(
        "One file with your settings, aliases, reminders and plugins with their data, and the log if you want.",
        Tone::Dim,
    ));
    about.push(Line::toned(&format!("Never in it: {}.", lower(LEFT_OUT)), Tone::Dim));
    about.push(Line::toned(&format!("{WRITTEN}."), Tone::Dim));
    let shown = if config.folder.is_empty() { "~/Backups".into() } else { config.folder.clone() };
    let keep = config.keep.max(1) as f32;
    let fields = vec![
        field(
            "folder",
            "Folder",
            "One that is copied somewhere else is best: a backup beside the original is lost with it",
            Input::Folder(shown),
        ),
        field(
            "every",
            "By itself",
            "",
            Input::Choice {
                value: word(config.every).into(),
                options: [Every::Off, Every::Daily, Every::Weekly].map(|e| word(e).to_string()).into(),
            },
        ),
        field(
            "keep",
            "How many stay",
            "Older ones are deleted, but only those that were made here",
            Input::Slider { value: keep, min: 1., max: keep.max(30.), step: 1. },
        ),
        field("log", "With the log", TYPED, Input::Switch(config.log)),
    ];
    let rows: Vec<Row> = list(record, folder).iter().map(row).collect();
    let mut buttons = vec![button("now", "Back up now", Tone::Accent)];
    buttons.extend(undo.then(|| button("undo", "Undo the last restore…", Tone::Normal)));
    Page {
        id,
        press,
        by: "Backup".into(),
        title: "Backup".into(),
        columns: 1,
        cards: vec![
            card("about", "", Body::Text(about)),
            card(SETTINGS, "", Body::Form { fields, submit: "Save".into() }),
            card(FILES, "Bring one back", Body::List { rows, search: false, empty: "None in this folder".into() }),
            card(
                FILE,
                "",
                Body::Form { fields: vec![field(FILE, "Another file", "", Input::File(String::new()))], submit: "Look into it".into() },
            ),
        ],
        buttons,
        ..Page::default()
    }
}

fn row(made: &Made) -> Row {
    let mut note = size(made.size);
    if !made.log {
        note += ", no log";
    }
    if !made.whole {
        note += ", not whole";
    }
    let title = time(made.at, DAY);
    Row { id: made.path().to_string_lossy().into_owned(), title, subtitle: clean(&made.name), note, ..Row::default() }
}

/// In the middle of a sentence.
fn lower(text: &str) -> String {
    let mut all = text.chars();
    all.next().map(|c| c.to_lowercase().chain(all).collect()).unwrap_or_default()
}

/// The question before anything is replaced. `last`: what could be taken back until now.
pub fn question(id: u64, press: u64, opened: &Opened, last: Option<&Last>) -> Page {
    let about = &opened.about;
    let made = [(about.at > 0).then(|| time(about.at, DAY)), Some(clean(&about.made_by)).filter(|b| !b.is_empty())];
    let made: Vec<String> = made.into_iter().flatten().collect();
    let mut text = vec![Line::plain(&format!("{}: {}", paths::short(&opened.path), cut(&made.join(", by "), 200)))];
    let bad = |t: String| Line::toned(&t, Tone::Warn);
    text.extend(
        about
            .missing
            .keys()
            .take(20)
            .map(|id| bad(format!("“{}” is missing in it, because it couldn't be saved then.", cut(&make::label(id), 60)))),
    );
    text.extend(opened.useless.iter().take(20).map(|t| Line::toned(&format!("Not offered: {}", cut(t, 300)), Tone::Dim)));
    let what = "What you choose here replaces what is there now.";
    match last {
        None => text.push(Line::plain(&format!(
            "{what} That is kept exactly as it is, for 7 days or until you restore something again: “{UNDO}” brings it back."
        ))),
        // There is only one way back.
        Some(last) => {
            text.push(Line::plain(what));
            text.push(bad(format!(
                "You can go back to before {} only until you restore this. After that, “{UNDO}” leads to how things are now.",
                time(last.at, DAY)
            )));
        }
    }
    if let Some(last) = last.filter(|last| !last.again.is_empty()) {
        text.push(bad(format!(
            "The last undo isn't finished: “{UNDO}” still has to bring back {}. If you choose that here, how it was can't come back any more.",
            quoted(&last.again)
        )));
    }
    if opened.pieces.iter().any(|p| !p.warn.is_empty()) {
        text.push(bad("What has a warning is off. Switch it on only if this file is yours, and if you want that.".into()));
    }
    text.push(Line::toned(
        "Plugins ask for their permissions again. Passwords and keys aren't in a backup, so type them in again. What no backup may hold stays \
         here as it is, such as notifications.",
        Tone::Dim,
    ));
    let fields = opened.pieces.iter().map(|p| Field {
        id: p.field(),
        label: cut(&p.title, 200),
        help: cut(&p.text, saved::SHOWN),
        warn: cut(&p.warn, 2000),
        input: Input::Switch(p.warn.is_empty()),
    });
    Page {
        id,
        press,
        by: "Backup".into(),
        title: "Restore this backup?".into(),
        columns: 1,
        cards: [card("about", "", Body::Text(text)), card(PIECES, "", Body::Form { fields: fields.collect(), submit: "Restore".into() })]
            .into_iter()
            .chain(opened.pieces.iter().enumerate().filter(|(_, p)| !p.more.is_empty()).map(|(n, p)| more(n, &p.title, &p.more)))
            .collect(),
        buttons: vec![button("later", "Not now", Tone::Normal)],
        ..Page::default()
    }
}

/// What has no room beside the switch, to look through.
fn more(n: usize, title: &str, lines: &[String]) -> Card {
    let mut rows = vec![];
    for (n, line) in lines.iter().enumerate() {
        let letters: Vec<char> = line.chars().collect();
        // A row shows only one line, and cuts it. So a long one goes on in the next row.
        for (part, letters) in letters.chunks(WIDE).enumerate() {
            let start = if part > 0 { "… " } else { "" };
            rows.push(Row { id: format!("{n}/{part}"), title: format!("{start}{}", letters.iter().collect::<String>()), ..Row::default() });
        }
    }
    let title = format!("The others of “{}”: {}", cut(title, 100), lines.len());
    card(&format!("more-{n}"), &title, Body::List { rows, search: true, empty: "Nothing has these letters".into() })
}

/// The question before a restore is taken back, or an undo.
pub fn undo(id: u64, press: u64, last: &Last) -> Page {
    let mut text = vec![Line::plain(&format!("{}: {}", time(last.at, DAY), cut(&clean(&last.what), 300)))];
    if !last.again.is_empty() {
        let what = format!("That couldn't bring back {}. Only this is tried again now, and the rest stays as it is.", quoted(&last.again));
        text.push(Line::toned(&what, Tone::Warn));
    }
    text.extend(last.said.iter().take(20).map(|line| Line::toned(&cut(&clean(line), 1000), Tone::Dim)));
    text.push(Line::plain(
        "Undo brings back exactly what that has replaced, also if you have changed it since. What it has added goes away.",
    ));
    text.push(Line::plain("What wasn't here before and was changed by you since stays, and so does what is new in the log."));
    text.push(Line::toned("“backup undo” once more takes the undo back, for 7 days or until you restore something again.", Tone::Dim));
    Page {
        id,
        press,
        by: "Backup".into(),
        title: match last {
            Last { again, .. } if !again.is_empty() => "Finish the undo?",
            last if last.what == UNDO => "Take the undo back?",
            _ => "Undo the last restore?",
        }
        .into(),
        columns: 1,
        cards: vec![card("about", "", Body::Text(text)), card(PIECES, "", Body::Form { fields: vec![], submit: "Undo".into() })],
        buttons: vec![button("later", "Not now", Tone::Normal)],
        ..Page::default()
    }
}

/// “Notes”, “Log”
fn quoted(names: &[String]) -> String {
    names.iter().map(|name| format!("“{}”", cut(name, 60))).collect::<Vec<_>>().join(", ")
}

fn cut(text: &str, longest: usize) -> String {
    if text.chars().count() <= longest { text.into() } else { text.chars().take(longest - 1).chain(['…']).collect() }
}

/// While it works.
pub fn busy(text: &str) -> Card {
    card("about", "", Body::Text(vec![Line::toned(text, Tone::Dim)]))
}

/// The settings as the form gives them. An error is for the user.
pub fn settings(values: &BTreeMap<String, Value>) -> Result<config::Backup, String> {
    let text = |id: &str| values.get(id).and_then(Value::as_str).unwrap_or_default().trim();
    let every = match text("every") {
        "daily" => Every::Daily,
        "weekly" => Every::Weekly,
        _ => Every::Off,
    };
    let folder = text("folder");
    if !folder.is_empty() {
        full(folder)?;
    }
    let keep = values.get("keep").and_then(Value::as_f64).unwrap_or(5.).clamp(1., 100.) as u32;
    Ok(config::Backup { folder: folder.into(), every, keep, log: values.get("log") != Some(&Value::Bool(false)) })
}

/// "~/Backups" as a path.
pub fn full(folder: &str) -> Result<PathBuf, String> {
    let home = || std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute()).ok_or("your home folder isn't known");
    let path = match folder.strip_prefix("~/") {
        Some(rest) => home()?.join(rest),
        None if folder == "~" => home()?,
        None => folder.into(),
    };
    if path.is_absolute() { Ok(path) } else { Err(format!("“{}” isn't a whole path. Write it from / or ~", clean(folder))) }
}
