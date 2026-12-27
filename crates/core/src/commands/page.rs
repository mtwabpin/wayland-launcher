//! The page `settings`: all of the table in `settings/keys.rs`, the searches, the aliases, and which commands are off. It is made anew after each
//! change, and the window keeps what the user is typing meanwhile.
mod results;

use super::change::{exists, origin, shown_as};
use super::{Own, status};
use crate::config::ALWAYS_ON;
use crate::page::{Body, Button, Card, Field, Input, Page, PageEvent, Row};
use crate::settings::keys::{Group, Key, Kind};
use crate::settings::{self, Loaded, SEARCHES, keys};
use crate::{CommandInfo, Engine, Line, Status, Tone, lock, paths};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub const PROVIDER: &str = "core";
const ID: u64 = 1;

/// The groups of the table, and then what isn't in it.
const TABS: [(&str, Option<Group>); 10] = [
    ("Look", Some(Group::Look)),
    ("Window", Some(Group::Window)),
    ("Search", Some(Group::Search)),
    ("Wallpaper", Some(Group::Wallpaper)),
    ("Calendar", Some(Group::Calendar)),
    ("Plugins", Some(Group::Plugins)),
    ("Private", Some(Group::Private)),
    ("More", Some(Group::More)),
    (COMMANDS, None),
    (ALIASES, None),
];
const COMMANDS: &str = "Commands";
const ALIASES: &str = "Aliases";

#[derive(Default)]
pub struct Settings {
    open: Mutex<Option<Open>>,
    queue: Mutex<Queue>,
}

#[cfg(test)]
impl Settings {
    pub fn is_open(&self) -> bool {
        lock(&self.open).is_some()
    }
}

/// The page as the user has it now.
#[derive(Default)]
struct Open {
    tab: usize,
    /// What the user looks for, in place of a tab.
    find: String,
    /// The field for that had this in it when it was made.
    first: String,
    /// A field with a new number is a new one for the window, which then forgets what was typed or chosen there.
    round: BTreeMap<String, u32>,
    /// What is wrong with a value, by the field.
    wrong: BTreeMap<String, String>,
}

/// Values from sliders and switches that nobody has set yet. Only the last one of each counts.
#[derive(Default)]
struct Queue {
    busy: bool,
    values: Vec<(String, Value)>,
}

impl Open {
    fn id(&self, name: &str) -> String {
        format!("{name}#{}", self.round.get(name).unwrap_or(&0))
    }
    fn renew(&mut self, name: &str) {
        *self.round.entry(name.into()).or_default() += 1;
    }
    fn say(&mut self, name: &str, result: Result<(), String>) {
        match result {
            Ok(()) => drop(self.wrong.remove(name)),
            Err(e) => drop(self.wrong.insert(name.into(), crate::sentence(&e))),
        }
    }
    fn field(&self, name: &str, label: &str, help: &str, input: Input) -> Field {
        let warn = self.wrong.get(name).cloned().unwrap_or_default();
        Field { id: self.id(name), label: label.into(), help: help.into(), warn, input }
    }
}

fn name_of(field: &str) -> &str {
    field.split('#').next().unwrap_or(field)
}

pub fn card(id: &str, title: &str, body: Body) -> Card {
    Card { id: id.into(), title: title.into(), column: 0, body }
}

fn form(id: &str, fields: Vec<Field>, submit: &str) -> Card {
    card(id, "", Body::Form { fields, submit: submit.into() })
}

fn text(value: &str, hint: &str) -> Input {
    Input::Text { value: value.into(), hint: hint.into(), lines: 1 }
}

/// Counts at once, without a button for it.
fn at_once(key: &Key) -> bool {
    matches!(key.kind, Kind::Switch | Kind::Number { .. } | Kind::Choice(_) | Kind::Theme)
}

fn input(key: &Key, loaded: &Loaded) -> Input {
    let value = key.get(&mut loaded.config.clone());
    let string = || value.as_str().unwrap_or_default().to_string();
    match &key.kind {
        Kind::Switch => Input::Switch(value == Value::Bool(true)),
        Kind::Number { slider: (min, max, step), .. } => {
            let (value, min, max) = (value.as_f64().unwrap_or_default() as f32, *min as f32, *max as f32);
            // Somebody may have written more than the slider goes to, and it shouldn't show something else.
            Input::Slider { value, min: min.min(value), max: max.max(value), step: *step as f32 }
        }
        Kind::Choice(all) => Input::Choice { value: string(), options: all.iter().map(|c| c.to_string()).collect() },
        Kind::Theme => Input::Choice { value: string(), options: loaded.themes.iter().map(|t| t.name.clone()).collect() },
        Kind::Folder(_) => Input::Folder(string()),
        Kind::Font => text(&string(), "The launcher's own"),
        Kind::Text(rule) => {
            let value = string();
            text(rule.names.iter().find(|n| n.1 == value).map_or(value.as_str(), |n| n.0), "None")
        }
        Kind::Words(_) | Kind::List(_) => {
            let words: Vec<String> = value.as_array().into_iter().flatten().filter_map(Value::as_str).map(super::change::quoted).collect();
            text(&words.join(" "), "Found by itself")
        }
    }
}

/// The path from a field for folders, as somebody would write it.
fn typed_path(path: &str) -> String {
    if path.starts_with('/') { paths::short(Path::new(path.trim())) } else { path.trim().into() }
}

// ---------- what is on it ----------

impl Open {
    /// `lines`: of plugins, as they are now.
    fn page(&self, loaded: &Loaded, commands: &[CommandInfo], lines: &[Status], press: u64) -> Page {
        let find = Field {
            id: self.id("find"),
            label: String::new(),
            help: String::new(),
            warn: String::new(),
            input: text(&self.first, "Find a setting, or “changed” for those that are changed here"),
        };
        let mut cards = vec![form("find", vec![find], "")];
        let mut said: Vec<Line> = loaded.problems.iter().map(|p| Line::toned(p, Tone::Warn)).collect();
        said.extend(self.wrong.get("").map(|w| Line::toned(w, Tone::Warn)));
        if !said.is_empty() {
            cards.push(card("said", "", Body::Text(said)));
        }
        if self.find.trim().is_empty() {
            match TABS[self.tab] {
                (_, Some(group)) => {
                    cards.extend(self.settings(&keys::all().filter(|k| k.group == group).collect::<Vec<_>>(), loaded, lines));
                    if group == Group::Search {
                        cards.extend(self.searches(loaded));
                    }
                }
                (COMMANDS, _) => cards.push(off(loaded, commands)),
                _ => cards.extend(self.aliases(loaded)),
            }
        } else {
            cards.extend(self.found(loaded, commands, lines));
        }
        Page {
            id: ID,
            title: "Settings".into(),
            tabs: TABS.map(|t| t.0.to_string()).into(),
            tab: self.tab,
            columns: 1,
            cards,
            press,
            ..Page::default()
        }
    }

    fn found(&self, loaded: &Loaded, commands: &[CommandInfo], lines: &[Status]) -> Vec<Card> {
        let text = self.find.to_lowercase();
        let has = |all: &str| text.split_whitespace().all(|w| all.to_lowercase().contains(w));
        let group = |key: &Key| TABS.iter().find(|t| t.1 == Some(key.group)).map_or("", |t| t.0);
        // “changed” finds those that are changed here.
        let words = |k: &Key| format!("{} {} {} {} {}", group(k), k.name, k.label, k.about, origin(loaded, k.name));
        let keys: Vec<&Key> = keys::all().filter(|k| has(&words(k))).collect();
        let mut cards = self.settings(&keys, loaded, lines);
        if keys.iter().any(|k| k.name == "commands_off") {
            cards.push(off(loaded, commands));
        }
        if has("searches web address") {
            cards.extend(self.searches(loaded));
        } else if has("changed here") {
            cards.extend(changed_searches(loaded));
        }
        if has("aliases short names lines") {
            cards.extend(self.aliases(loaded));
        }
        if cards.is_empty() {
            let none = match text.trim() {
                "changed" | "changed here" => "Nothing is changed here.",
                _ => "No setting has this in its name or its description.",
            };
            cards.push(card("none", "", Body::Text(vec![Line::toned(none, Tone::Dim)])));
        }
        cards
    }

    /// These settings: first those that count at once, then texts with one button to save them, then a list for each list, and what is changed.
    fn settings(&self, keys: &[&'static Key], loaded: &Loaded, lines: &[Status]) -> Vec<Card> {
        let mut cards = vec![];
        for (id, submit, now) in [("now", "", true), ("texts", "Save", false)] {
            let fits = |k: &&&Key| at_once(k) == now && !matches!(k.kind, Kind::List(_));
            let fields: Vec<Field> = keys.iter().filter(fits).map(|k| self.setting(k, loaded)).collect();
            if !fields.is_empty() {
                cards.push(form(id, fields, submit));
            }
        }
        let results = |k: &Key| [results::HIDE, results::ORDER].contains(&k.name);
        let both = keys.iter().any(|k| results(k));
        if both {
            cards.extend(results::cards(loaded));
        }
        for key in keys.iter().filter(|k| matches!(k.kind, Kind::List(_)) && k.name != "commands_off" && !results(k)) {
            match key.name {
                status::OFF => cards.extend(status::switches(lines.to_vec(), loaded)),
                _ => cards.extend(self.list(key, loaded)),
            }
        }
        // That list is about both of its settings, also when only one of them was looked for.
        let shown = keys::all().filter(|k| keys.iter().any(|one| one.name == k.name) || (both && results(k)));
        cards.extend(changed(shown.map(|k| (k.name.to_string(), k.label)), loaded));
        cards
    }

    fn setting(&self, key: &Key, loaded: &Loaded) -> Field {
        let about = key.about.trim_end_matches('.');
        let help = match origin(loaded, key.name) {
            "" => about.to_string(),
            settings::FILE => format!("{about} · From {}", settings::FILE),
            from => format!("{about} · {}", crate::sentence(from)),
        };
        self.field(key.name, key.label, &help, input(key, loaded))
    }

    fn list(&self, key: &Key, loaded: &Loaded) -> [Card; 2] {
        let value = key.get(&mut loaded.config.clone());
        let all = value.as_array().into_iter().flatten().filter_map(Value::as_str);
        let row = |t: &str| Row { id: t.into(), title: key.part(t), buttons: vec![button("remove", "Remove")], ..Row::default() };
        let title = match origin(loaded, key.name) {
            "" => key.label.to_string(),
            from => format!("{} · {}", key.label, crate::sentence(from)),
        };
        let field = match key.name {
            "files.folders" => Input::Folder(String::new()),
            _ => text("", key.example()),
        };
        [
            card(
                &format!("list:{}", key.name),
                &title,
                Body::List { rows: all.map(row).collect(), search: false, empty: key.about.into() },
            ),
            form(&format!("add:{}", key.name), vec![self.field(key.name, "One more", "", field)], "Add"),
        ]
    }

    fn searches(&self, loaded: &Loaded) -> Vec<Card> {
        let row = |(name, address): (&String, &String)| Row {
            id: name.clone(),
            title: name.clone(),
            subtitle: address.clone(),
            note: origin(loaded, &format!("{SEARCHES}.{name}")).into(),
            buttons: vec![button("remove", "Remove")],
            ..Row::default()
        };
        let list = Body::List { rows: loaded.config.searches.iter().map(row).collect(), search: false, empty: "None".into() };
        let fields = vec![
            self.field("search", "Name", "“gh some words” searches there then", text("", "gh")),
            self.field("address", "Address", "With %s where the words go", text("", "https://example.org/?q=%s")),
        ];
        let mut cards = vec![card(SEARCHES, "Searches in the browser", list), form("new search", fields, "Add")];
        cards.extend(changed_searches(loaded));
        cards
    }

    fn aliases(&self, loaded: &Loaded) -> [Card; 2] {
        let row = |(name, line): (&String, &String)| {
            let own = loaded.own_aliases.contains_key(name);
            Row {
                id: name.clone(),
                title: name.clone(),
                subtitle: line.clone(),
                note: if own { "" } else { settings::FILE }.into(),
                buttons: if own { vec![button("remove", "Remove")] } else { vec![] },
                ..Row::default()
            }
        };
        let rows: Vec<Row> = loaded.config.aliases.iter().map(row).collect();
        let search = rows.len() > 10;
        let fields = vec![
            self.field("alias", "Name", "One word", text("", "gs")),
            self.field(
                "line",
                "Stands for",
                "A line as you would type it. What you type after the name is added at the end",
                text("", "$ git status"),
            ),
        ];
        [
            card("aliases", "Short names for longer lines", Body::List { rows, search, empty: "None yet".into() }),
            form("new alias", fields, "Add"),
        ]
    }
}

pub fn button(id: &str, label: &str) -> Button {
    Button { id: id.into(), label: label.into(), tone: Tone::Normal }
}

/// What is changed here, with a button to let the files decide again.
fn changed<'a>(names: impl Iterator<Item = (String, &'a str)>, loaded: &Loaded) -> Option<Card> {
    let row = |(name, label): (String, &str)| {
        let here = loaded.chosen.get(&name)?;
        let otherwise = match loaded.in_file.get(&name) {
            Some(v) => format!("{} says {}", settings::FILE, shown_as(&name, v)),
            None => format!("Otherwise {}", settings::default(&name).map(|v| shown_as(&name, &v)).unwrap_or_default()),
        };
        let (now, buttons) = (shown_as(&name, here), vec![button("reset", "Reset")]);
        // A list can be long, and beside it nothing would be left of the title.
        let (note, subtitle) = match here {
            Value::Array(_) => (String::new(), format!("{now} · {otherwise}")),
            _ => (now, otherwise),
        };
        Some(Row { id: name.clone(), title: label.into(), subtitle, note, buttons, ..Row::default() })
    };
    let rows: Vec<Row> = names.filter_map(row).collect();
    (!rows.is_empty()).then(|| card("changed", "Changed here", Body::List { rows, search: false, empty: String::new() }))
}

/// The other settings of the group have a card like this too, so it has a name of its own.
fn changed_searches(loaded: &Loaded) -> Option<Card> {
    let names = loaded.chosen.keys().filter(|n| n.starts_with("searches."));
    changed(names.map(|n| (n.clone(), n.as_str())), loaded).map(|c| Card { id: "changed searches".into(), ..c })
}

/// Every command with a switch.
fn off(loaded: &Loaded, commands: &[CommandInfo]) -> Card {
    let off = &loaded.config.commands_off;
    let mut rows: Vec<Row> = commands
        .iter()
        .filter(|c| keys::word(&c.name) && !ALWAYS_ON.contains(&c.name.as_str()) && !off.contains(&c.name))
        .map(|c| Row { id: c.name.clone(), title: c.name.clone(), subtitle: c.about.clone(), on: Some(true), ..Row::default() })
        .collect();
    rows.extend(off.iter().map(|name| Row {
        id: name.clone(),
        title: name.clone(),
        subtitle: "Off".into(),
        on: Some(false),
        ..Row::default()
    }));
    rows.sort_by(|a, b| a.title.cmp(&b.title));
    card("commands", "Which commands there are", Body::List { rows, search: true, empty: String::new() })
}

// ---------- what the user does there ----------

impl Own {
    /// `words`: a tab, or what to look for.
    pub fn settings_page(&self, engine: &Engine, words: &str, press: u64) {
        let word = words.trim().to_lowercase();
        let tab = TABS.iter().position(|t| !word.is_empty() && t.0.to_lowercase() == word);
        let find = if tab.is_none() { words.trim().to_string() } else { String::new() };
        let mut open = lock(&self.page.open);
        // New numbers for the fields: the window may still have the page from before.
        let mut new = Open {
            round: open.take().map(|o| o.round).unwrap_or_default(),
            tab: tab.unwrap_or(0),
            first: find.clone(),
            find,
            ..Open::default()
        };
        new.renew("find");
        self.send_page(engine, open.insert(new), press);
    }

    fn send_page(&self, engine: &Engine, open: &Open, press: u64) {
        let loaded = self.state.lock().unwrap().loaded.clone();
        engine.page(PROVIDER, open.page(&loaded, &engine.commands(), &engine.lines(), press));
    }

    /// The settings are different now, or something on the page is.
    pub fn redraw(&self, engine: &Engine) {
        // A slider that still moves: soon there is another value.
        if !lock(&self.page.queue).values.is_empty() {
            return;
        }
        if let Some(open) = &*lock(&self.page.open) {
            self.send_page(engine, open, 0);
        }
    }

    fn on_page(&self, change: impl FnOnce(&mut Open)) {
        if let Some(open) = &mut *lock(&self.page.open) {
            change(open);
        }
    }

    pub fn page_event(self: &Arc<Self>, page: u64, event: PageEvent) {
        let Ok(engine) = self.engine() else { return };
        if page != ID {
            return;
        }
        match event {
            PageEvent::Closed => {
                *lock(&self.page.open) = None;
                self.settled();
                // A change that came just then would have opened it again.
                engine.close_page(PROVIDER, ID);
                return;
            }
            PageEvent::Tab(tab) => self.on_page(|o| {
                o.tab = tab.min(TABS.len() - 1);
                (o.find, o.first) = Default::default();
                o.wrong.clear();
                o.renew("find");
            }),
            PageEvent::Change { card, value, .. } if card == "find" => self.on_page(|o| o.find = value.as_str().unwrap_or_default().into()),
            PageEvent::Change { card, field, value } if card == "now" => return self.later(name_of(&field), value),
            PageEvent::Submit { card, values } => {
                let values =
                    values.into_iter().filter_map(|(field, v)| Some((name_of(&field).to_string(), v.as_str()?.to_string()))).collect();
                self.submit(&engine, &card, values);
            }
            // All three settings have those in them that are off.
            PageEvent::Check { card, row, on } => {
                let name = match card.as_str() {
                    results::CARD => results::HIDE,
                    status::SWITCHES => status::OFF,
                    _ => "commands_off",
                };
                let result = keys::find(name).ok_or_else(String::new).and_then(|key| {
                    self.set_list(&engine, key, |all| {
                        all.retain(|c| c.as_str() != Some(row.as_str()));
                        if !on {
                            all.push(row.into());
                        }
                        Ok(())
                    })
                });
                self.on_page(|o| o.say("", result));
            }
            PageEvent::Row { card, row, button: Some(button) } => {
                let result = self.row(&engine, &card, &row, &button);
                self.on_page(|o| o.say("", result));
            }
            _ => return,
        }
        self.redraw(&engine);
    }

    /// The button on a row: reset or remove, or its place.
    fn row(&self, engine: &Engine, card: &str, row: &str, button: &str) -> Result<(), String> {
        match card {
            "changed" | "changed searches" => self.set(engine, row, Value::Null, "", false),
            SEARCHES => self.set(engine, &format!("{SEARCHES}.{row}"), "".into(), "", false),
            "aliases" => self.set_alias(engine, row, None),
            results::CARD => keys::find(results::ORDER).map_or(Ok(()), |key| {
                self.set_list(engine, key, |all| {
                    results::moved(all, row, button);
                    Ok(())
                })
            }),
            _ => match card.strip_prefix("list:").and_then(keys::find) {
                Some(key) => self.set_list(engine, key, |all| {
                    all.retain(|v| v.as_str() != Some(row));
                    Ok(())
                }),
                None => Ok(()),
            },
        }
    }

    fn submit(&self, engine: &Engine, card: &str, values: BTreeMap<String, String>) {
        let get = |name: &str| values.get(name).map(|v| v.trim()).unwrap_or_default();
        // An added one leaves its fields empty for the next, and what doesn't fit stays there to be changed.
        let added = |fields: &[&str], result: Result<(), String>| {
            self.on_page(|o| {
                if result.is_ok() {
                    fields.iter().for_each(|f| o.renew(f));
                }
                o.say(fields[fields.len() - 1], result);
            })
        };
        match card {
            "find" => self.on_page(|o| o.find = get("find").into()),
            "texts" => {
                for (name, value) in &values {
                    let result = self.save_text(engine, name, value);
                    self.on_page(|o| o.say(name, result));
                }
            }
            "new search" => {
                let (name, address) = (get("search"), get("address"));
                let result = match (name, address) {
                    ("", _) | (_, "") => Err("it needs a name and an address".into()),
                    _ => self.set(engine, &format!("{SEARCHES}.{name}"), address.into(), address, false),
                };
                added(&["search", "address"], result);
            }
            "new alias" => {
                let (name, line) = (get("alias"), get("line"));
                let result = match line {
                    "" => Err("it needs a line that it stands for".into()),
                    _ => crate::parse::alias(name, line).and_then(|()| self.set_alias(engine, name, Some(line))),
                };
                added(&["alias", "line"], result);
            }
            _ => {
                let Some(key) = card.strip_prefix("add:").and_then(keys::find) else { return };
                let new = typed_path(get(key.name));
                if !new.is_empty() {
                    let result = self.set_list(engine, key, |all| {
                        if !all.iter().any(|v| v.as_str() == Some(new.as_str())) {
                            all.push(new.as_str().into());
                        }
                        Ok(())
                    });
                    added(&[key.name], result);
                }
            }
        }
    }

    /// Only what the user has changed, because the button saves all of them.
    fn save_text(&self, engine: &Engine, name: &str, typed: &str) -> Result<(), String> {
        let Some(key) = keys::find(name).filter(|k| !at_once(k)) else { return Ok(()) };
        let folder = matches!(key.kind, Kind::Folder(_));
        let typed = if folder { typed_path(typed) } else { typed.trim().to_string() };
        let before = match input(key, &self.state.lock().unwrap().loaded) {
            Input::Text { value, .. } => value,
            Input::Folder(path) => typed_path(&path),
            _ => return Ok(()),
        };
        if typed == before {
            return Ok(());
        }
        let value = if typed.is_empty() { key.empty() } else { key.typed(&typed) };
        self.set(engine, name, value, &typed, false)
    }

    /// For what changes many times a second. The page doesn't wait for it, and what comes meanwhile replaces what hasn't been set yet.
    fn later(self: &Arc<Self>, name: &str, value: Value) {
        if !exists(name) {
            return;
        }
        let mut queue = lock(&self.page.queue);
        queue.values.retain(|v| v.0 != name);
        queue.values.push((name.into(), value));
        if std::mem::replace(&mut queue.busy, true) {
            return;
        }
        drop(queue);
        let own = self.clone();
        if let Err(e) = std::thread::Builder::new().spawn(move || own.work()) {
            crate::complain(e);
            self.work();
        }
    }

    fn work(&self) {
        let next = || {
            let mut queue = lock(&self.page.queue);
            queue.busy = !queue.values.is_empty();
            if queue.busy { Some(queue.values.remove(0)) } else { None }
        };
        while let Some((name, value)) = next() {
            let Ok(engine) = self.engine() else { continue };
            self.on_page(|o| drop(o.wrong.remove(&name)));
            if let Err(e) = self.set(&engine, &name, value.clone(), &value.to_string(), true) {
                self.on_page(|o| {
                    o.renew(&name); // Or the switch would stay where the user has put it.
                    o.say(&name, Err(e));
                });
                self.redraw(&engine);
            }
        }
    }
}
