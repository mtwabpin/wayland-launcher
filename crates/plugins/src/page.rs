//! Pages: what a plugin wrote turned into what the window shows, and the worker that stays while its page is open.
use crate::api;
use crate::background::tell_as;
use crate::host::{Host, Plugin};
use crate::pictures::{self, Pictures};
use crate::process::End;
use crate::run::{Run, Stop};
use crate::screen::Target;
use crate::values::{any_text, cells, lines, list, object, plain, tone};
use launcher_core::entry::clean;
use launcher_core::page::{Body, Button, Card, ChartKind, Field, Input, Page, PageEvent, Picture, Row, Series};
use launcher_core::{Activation, Engine, Line, Source, Tone};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Weak;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const CARDS: usize = 50;
const ROWS: usize = 2000;
const FEW: usize = 20;
const FIELDS: usize = 50;
/// The pictures of a page together, in bytes, and its shaders. The window gets a new copy of those with each version of the page.
const PICTURES: usize = 16 << 20;
const SHADERS: usize = 256 << 10;
/// Before the id of a field with a file, only between the window and here. So a path that the user chose can't be confused with a text that a plugin
/// has put into another field, however often it changes its page meanwhile.
const FILE: &str = "file!";
/// The card that shows what went wrong. No plugin can have one with this id.
const ERROR: &str = "error!";

// ---------- what a plugin writes ----------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PageIn {
    #[serde(deserialize_with = "any_text")]
    title: String,
    #[serde(default)]
    tabs: Value,
    #[serde(default)]
    tab: usize,
    #[serde(default = "one")]
    columns: u8,
    #[serde(default)]
    cards: Value,
    #[serde(default)]
    buttons: Value,
    /// The id of the button that Escape presses.
    back: Option<String>,
    #[serde(default)]
    keys: Value,
    /// Seconds between two ticks.
    every: Option<f64>,
    /// It gets every key, for games and the like.
    #[serde(default)]
    screen: bool,
}

fn one() -> u8 {
    1
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct CardIn {
    #[serde(deserialize_with = "any_text")]
    id: String,
    #[serde(deserialize_with = "any_text")]
    title: String,
    /// 1 or 2.
    column: Option<u8>,
    // One of these says what kind of card it is.
    text: Option<Value>,
    stat: Option<Value>,
    progress: Option<f32>,
    image: Option<String>,
    code: Option<String>,
    list: Option<Value>,
    table: Option<Value>,
    chart: Option<ChartKind>,
    form: Option<Value>,
    grid: Option<Value>,
    buttons: Option<Value>,
    shader: Option<String>,
    // And these belong to some kinds.
    tone: Option<Value>,
    #[serde(deserialize_with = "any_text")]
    label: String,
    #[serde(deserialize_with = "any_text")]
    language: String,
    #[serde(deserialize_with = "any_text")]
    empty: String,
    #[serde(deserialize_with = "any_text")]
    unit: String,
    /// The text on the button, or false for none.
    submit: Option<Value>,
    search: bool,
    sort: bool,
    head: Value,
    labels: Value,
    series: Value,
    selected: Option<usize>,
    params: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeriesIn {
    #[serde(deserialize_with = "any_text")]
    name: String,
    values: Vec<Option<f32>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RowIn {
    #[serde(default, deserialize_with = "any_text")]
    id: String,
    #[serde(deserialize_with = "any_text")]
    title: String,
    #[serde(default, deserialize_with = "any_text")]
    subtitle: String,
    #[serde(default, deserialize_with = "any_text")]
    note: String,
    check: Option<bool>,
    #[serde(default)]
    buttons: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ButtonIn {
    id: String,
    #[serde(deserialize_with = "any_text")]
    label: String,
    tone: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyIn {
    key: String,
    #[serde(deserialize_with = "any_text")]
    label: String,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct FieldIn {
    id: String,
    #[serde(deserialize_with = "any_text")]
    label: String,
    #[serde(deserialize_with = "any_text")]
    help: String,
    #[serde(deserialize_with = "any_text")]
    warn: String,
    // One of these says what kind of field it is, and holds its value.
    text: Option<Value>,
    choice: Option<Value>,
    switch: Option<bool>,
    date: Option<String>,
    slider: Option<f32>,
    /// Only true: which file it is only the user says.
    file: Option<bool>,
    // And these belong to some kinds.
    #[serde(deserialize_with = "any_text")]
    hint: String,
    lines: Option<u8>,
    options: Value,
    min: Option<f32>,
    max: Option<f32>,
    step: Option<f32>,
}

/// A list of at most `most`, or nothing at all.
fn all<T>(v: &Value, what: &str, most: usize, make: impl Fn(&Value) -> Result<T, String>) -> Result<Vec<T>, String> {
    if v.is_null() {
        return Ok(vec![]);
    }
    let rows = list(v).ok_or_else(|| format!("{what} must be a list"))?;
    if rows.len() > most {
        return Err(format!("{what} can have {most} at most, not {}", rows.len()));
    }
    rows.iter().enumerate().map(|(i, v)| make(v).map_err(|e| format!("{what}, number {}: {e}", i + 1))).collect()
}

fn texts(v: &Value, what: &str, most: usize) -> Result<Vec<String>, String> {
    all(v, what, most, |v| plain(v).map(|t| clean(&t)).ok_or_else(|| "this must be text".into()))
}

fn button(v: &Value) -> Result<Button, String> {
    let b: ButtonIn = object(v)?;
    Ok(Button { id: b.id, label: clean(&b.label), tone: tone(b.tone.as_ref())? })
}

fn row(v: &Value) -> Result<Row, String> {
    let r: RowIn = match plain(v) {
        Some(title) => return Ok(Row { id: title.clone(), title: clean(&title), ..Row::default() }),
        None => object(v)?,
    };
    let title = clean(&r.title);
    Ok(Row {
        id: if r.id.is_empty() { title.clone() } else { r.id },
        title,
        subtitle: clean(&r.subtitle),
        note: clean(&r.note),
        check: r.check,
        buttons: all(&r.buttons, "buttons", FEW, button)?,
        ..Row::default()
    })
}

fn field(v: &Value) -> Result<Field, String> {
    let f: FieldIn = object(v)?;
    if f.id.is_empty() || f.id.starts_with(FILE) {
        return Err("a field needs an id of its own".into());
    }
    let kinds = [f.text.is_some(), f.choice.is_some(), f.switch.is_some(), f.date.is_some(), f.slider.is_some(), f.file == Some(true)];
    if kinds.iter().filter(|k| **k).count() != 1 {
        return Err(format!("“{}” needs its value in one of: text, choice, switch, date, slider, or file = true", clean(&f.id)));
    }
    let keep = |t: &str| t.lines().map(clean).collect::<Vec<_>>().join("\n");
    let input = if let Some(v) = &f.text {
        let value = plain(v).ok_or("text must be text")?;
        Input::Text { value: keep(&value), hint: clean(&f.hint), lines: f.lines.unwrap_or(1).clamp(1, 20) }
    } else if let Some(v) = &f.choice {
        let options = texts(&f.options, "options", ROWS)?;
        if options.is_empty() {
            return Err(format!("“{}” needs options = {{ \"one\", \"two\" }}", clean(&f.id)));
        }
        Input::Choice { value: clean(&plain(v).ok_or("choice must be text")?), options }
    } else if let Some(on) = f.switch {
        Input::Switch(on)
    } else if let Some(date) = &f.date {
        if !date.is_empty() && crate::time::parse(date, None).is_err() {
            return Err(format!("“{}” isn't a date. Write “2026-12-24”", clean(date)));
        }
        Input::Date(clean(date))
    } else if f.file == Some(true) {
        Input::File(String::new())
    } else {
        let (min, max) = (f.min.unwrap_or(0.0), f.max.unwrap_or(1.0));
        let step = f.step.unwrap_or((max - min) / 100.0);
        if !(min.is_finite() && max.is_finite() && min < max && step.is_finite() && step > 0.0) {
            return Err(format!("“{}”: min must be below max, and step above 0", clean(&f.id)));
        }
        let value = f.slider.filter(|v| v.is_finite()).unwrap_or(min);
        Input::Slider { value: value.clamp(min, max), min, max, step }
    };
    Ok(Field {
        label: clean(if f.label.is_empty() { &f.id } else { &f.label }),
        id: if matches!(input, Input::File(_)) { format!("{FILE}{}", f.id) } else { f.id },
        help: clean(&f.help),
        warn: clean(&f.warn),
        input,
    })
}

/// Bytes in pictures and in shaders.
fn weight(cards: &[Card]) -> (usize, usize) {
    cards.iter().fold((0, 0), |(p, s), c| match &c.body {
        Body::Image(new) => (p + new.0.len(), s),
        Body::Shader { source, .. } => (p, s + source.len()),
        _ => (p, s),
    })
}

/// `old`: the cards that are there, without the one that this one replaces.
fn card(v: &Value, number: usize, plugin: &Plugin, old: &[Card], web: &Pictures) -> Result<Card, String> {
    let c: CardIn = object(v)?;
    let kinds = [
        ("text", c.text.is_some()),
        ("stat", c.stat.is_some()),
        ("progress", c.progress.is_some()),
        ("image", c.image.is_some()),
        ("code", c.code.is_some()),
        ("list", c.list.is_some()),
        ("table", c.table.is_some()),
        ("chart", c.chart.is_some()),
        ("form", c.form.is_some()),
        ("grid", c.grid.is_some()),
        ("buttons", c.buttons.is_some()),
        ("shader", c.shader.is_some()),
    ];
    let there: Vec<&str> = kinds.iter().filter(|k| k.1).map(|k| k.0).collect();
    let [kind] = there.as_slice() else {
        let known = kinds.map(|k| k.0).join(", ");
        return Err(if there.is_empty() {
            format!("a card needs one of: {known}")
        } else {
            format!("a card is one thing, not {}", there.join(" and "))
        });
    };
    let nothing = Value::Null;
    let content = |v: &Option<Value>| lines(v.as_ref().unwrap_or(&nothing), tone(c.tone.as_ref())?);
    let body = match *kind {
        "text" => Body::Text(content(&c.text)?),
        "stat" => {
            let value = c.stat.as_ref().and_then(plain).ok_or("stat must be a text or a number")?;
            Body::Stat { value: clean(&value), label: clean(&c.label), tone: tone(c.tone.as_ref())? }
        }
        "progress" => {
            let value = c.progress.filter(|v| v.is_finite()).unwrap_or(0.0);
            Body::Progress { value: value.clamp(0.0, 1.0), label: clean(&c.label) }
        }
        "image" => {
            let name = c.image.as_deref().unwrap_or_default();
            let new = if pictures::is_address(name) { web.find(name) } else { Ok(plugin.held()?.picture(name)?.into()) };
            if new.as_ref().is_ok_and(|n| weight(old).0 + n.len() > PICTURES) {
                return Err(format!("the pictures of a page can have {} MB together", PICTURES >> 20));
            }
            match new {
                Ok(new) => Body::Image(Picture(new)),
                Err(why) => Body::Text(vec![Line::toned(&format!("There is no picture here: {why}"), Tone::Dim)]),
            }
        }
        "code" => {
            let text = c.code.as_deref().unwrap_or_default();
            Body::Code { text: text.lines().map(clean).collect::<Vec<_>>().join("\n"), language: clean(&c.language) }
        }
        "list" => {
            Body::List { rows: all(c.list.as_ref().unwrap_or(&nothing), "the list", ROWS, row)?, search: c.search, empty: clean(&c.empty) }
        }
        "table" => {
            let rows = all(c.table.as_ref().unwrap_or(&nothing), "the table", ROWS, |r| {
                cells(r).ok_or_else(|| "a row must be a list of texts".into())
            })?;
            Body::Table { head: texts(&c.head, "head", FIELDS)?, rows, sort: c.sort }
        }
        "chart" => {
            let numbers = |v: &Value| Vec::<Option<f32>>::deserialize(v).map_err(|_| "values must be numbers".to_string());
            // One series can be written as a plain list of numbers.
            let simple = list(&c.series).is_some_and(|s| s.iter().all(|v| v.is_number() || v.is_null()));
            let series = if simple {
                vec![Series { name: String::new(), values: numbers(&c.series)? }]
            } else {
                all(&c.series, "series", FEW, |v| object::<SeriesIn>(v).map(|s| Series { name: clean(&s.name), values: s.values }))?
            };
            if series.iter().any(|s| s.values.len() > ROWS) {
                return Err(format!("a series can have {ROWS} values at most"));
            }
            Body::Chart {
                kind: c.chart.expect("checked"),
                series,
                labels: texts(&c.labels, "labels", ROWS)?,
                unit: clean(&c.unit),
                selected: c.selected,
            }
        }
        "form" => {
            let fields = all(c.form.as_ref().unwrap_or(&nothing), "the form", FIELDS, field)?;
            let submit = match &c.submit {
                Some(Value::Bool(false)) => String::new(), // No button. Enter in a field still sends it.
                None | Some(Value::Bool(true)) => "Save".into(),
                Some(v) => clean(&plain(v).ok_or("submit must be text, or false for no button")?),
            };
            Body::Form { fields, submit }
        }
        "grid" => {
            let grid = content(&c.grid)?;
            if grid.len() > 100 || grid.iter().any(|l| l.text().chars().count() > 300) {
                return Err("a grid can have 100 lines of 300 characters at most".into());
            }
            Body::Grid(grid)
        }
        "buttons" => Body::Buttons(all(c.buttons.as_ref().unwrap_or(&nothing), "buttons", FEW, button)?),
        _ => {
            if !plugin.shipped {
                return Err("shader cards are only for plugins that come with the launcher".into());
            }
            let params =
                if c.params.is_null() || list(&c.params).is_some_and(<[Value]>::is_empty) { BTreeMap::new() } else { object(&c.params)? };
            let (file, source) = (c.shader.as_deref().unwrap_or_default(), plugin.held()?.code(c.shader.as_deref().unwrap_or_default())?);
            // The window insists on it, and says so less clearly.
            if !source.contains("mainImage") {
                return Err(format!("{file} has no “void mainImage(out vec4 color, in vec2 p)”"));
            }
            if weight(old).1 + source.len() > SHADERS {
                return Err(format!("the shaders of a page can have {} KB together", SHADERS >> 10));
            }
            Body::Shader { source, params }
        }
    };
    if c.id == ERROR {
        return Err(format!("a card can't have the id “{ERROR}”"));
    }
    let id = if c.id.is_empty() { number.to_string() } else { c.id };
    Ok(Card { id, title: clean(&c.title), column: c.column.unwrap_or(1).clamp(1, 2) - 1, body })
}

/// All buttons that send `PageEvent::Button`.
fn buttons(page: &Page) -> impl Iterator<Item = &Button> {
    let of_cards = page.cards.iter().filter_map(|c| if let Body::Buttons(all) = &c.body { Some(all) } else { None });
    page.buttons.iter().chain(of_cards.flatten())
}
/// The plugin only hears the id of a button, so no other one may have the id of one in a card.
fn one_each(page: &Page) -> Result<(), String> {
    let mut ids: BTreeSet<&str> = page.buttons.iter().map(|b| b.id.as_str()).collect();
    match buttons(page).skip(page.buttons.len()).find(|b| !ids.insert(&b.id)) {
        Some(twice) => Err(format!("two buttons have the id “{}”", clean(&twice.id))),
        None => Ok(()),
    }
}

/// The page, and the time between two ticks.
fn page(v: &Value, plugin: &Plugin, web: &Pictures) -> Result<(Page, Option<Duration>), String> {
    let p: PageIn = object(v)?;
    let cards = list(&p.cards).unwrap_or_default();
    if cards.len() > CARDS {
        return Err(format!("a page can have {CARDS} cards at most, not {}", cards.len()));
    }
    let mut new = vec![];
    for (i, v) in cards.iter().enumerate() {
        new.push(card(v, i + 1, plugin, &new, web).map_err(|e| format!("card {}: {e}", i + 1))?);
    }
    let cards = new;
    let mut ids = BTreeSet::new();
    if let Some(twice) = cards.iter().find(|c| !ids.insert(&c.id)) {
        return Err(format!("two cards have the id “{}”", clean(&twice.id)));
    }
    let tabs = texts(&p.tabs, "tabs", FEW)?;
    let main = plugin.manifest.as_ref().map_or("", |m| &m.main);
    let key = |v: &Value| object::<KeyIn>(v).map(|k| (clean(&k.key), clean(&k.label)));
    let every = match p.every {
        None => None,
        Some(s) if s.is_finite() && s >= 0.03 => Some(Duration::from_secs_f64(s.min(86400.0))),
        Some(_) => return Err("every is a number of seconds, 0.03 at least".into()),
    };
    if p.screen && !cards.iter().any(|c| matches!(c.body, Body::Grid(_))) {
        return Err("screen = true is for a page with a grid, which then gets every key".into());
    }
    let page = Page {
        all_keys: p.screen,
        // The window trusts this line. The id and not the name: only one plugin has it, and nobody can write a sentence into it.
        by: format!("{} plugin: {}", if main.ends_with(".js") { "JavaScript" } else { "Lua" }, plugin.id),
        title: clean(&p.title),
        tab: p.tab.min(tabs.len().saturating_sub(1)),
        tabs,
        columns: p.columns.clamp(1, 2),
        cards,
        buttons: all(&p.buttons, "buttons", FEW, button)?,
        keys: all(&p.keys, "keys", FEW, key)?,
        back: p.back,
        ..Page::default()
    };
    one_each(&page)?;
    if let Some(id) = page.back.as_ref().filter(|id| !buttons(&page).any(|b| b.id == **id)) {
        return Err(format!("back = “{}” must be the id of one of its buttons", clean(id)));
    }
    Ok((page, every))
}

// ---------- an open page ----------

pub enum Message {
    /// And when it happened: a page can be busy with something else.
    Event(PageEvent, Activation, Instant),
    /// The window is shown again, and the page may be old.
    Shown,
}

/// The page of a run.
pub struct Open {
    pub id: u64,
    engine: Weak<Engine>,
    page: Page,
    every: Option<Duration>,
    events: Option<Receiver<Message>>,
    /// The window doesn't have this version of the page yet.
    new: bool,
    /// Cards that the window doesn't have yet, by place.
    changed: BTreeSet<usize>,
    /// The page shows an error on top.
    error: bool,
}

impl Open {
    pub fn changed(&self) -> bool {
        self.new || !self.changed.is_empty()
    }
    pub fn flush(&mut self) {
        if self.new {
            return self.show(None);
        }
        if let Some(e) = self.engine.upgrade() {
            for i in std::mem::take(&mut self.changed) {
                e.card(crate::ID, self.id, self.page.cards[i].clone());
            }
        }
    }
    fn show(&mut self, error: Option<&str>) {
        self.changed.clear();
        (self.new, self.error) = (false, error.is_some());
        let mut page = self.page.clone();
        if let Some(text) = error {
            let text = text.lines().map(|l| Line::toned(l, Tone::Error)).collect();
            page.cards.insert(0, Card { id: ERROR.into(), title: String::new(), column: 0, body: Body::Text(text) });
        }
        if let Some(e) = self.engine.upgrade() {
            e.page(crate::ID, page);
        }
    }
}

/// `page.open`, `page.card` and `page.close`.
pub fn call(run: &mut Run, name: &str, args: &[Value]) -> Result<Result<Value, String>, Stop> {
    let nothing = Value::Null;
    // What is wrong with a page that may not open is said before anybody goes to the web for it.
    let cards = match name {
        "page.open" if run.asked => args.first().and_then(|p| p.get("cards")).and_then(list).unwrap_or_default(),
        "page.card" if run.screen.page.is_some() => std::slice::from_ref(args.get(1).unwrap_or(&nothing)),
        _ => &[],
    };
    if let Err(e) = pictures::get(run, &cards[..cards.len().min(CARDS)])? {
        return Ok(Err(format!("{name}: {e}")));
    }
    Ok(change(run, name, args))
}

fn change(run: &mut Run, name: &str, args: &[Value]) -> Result<Value, String> {
    let plugin = run.plugin.clone();
    let first = args.first().unwrap_or(&Value::Null);
    match name {
        "page.open" => {
            if !run.asked {
                return Err("a page opens only when the user asked for it: from a command, a result or another page".into());
            }
            let (page, every) = page(first, &plugin, &run.pictures).map_err(|e| format!("page.open: {e}"))?;
            loaded(run, &page.cards)?;
            let open = match &mut run.screen.page {
                Some(open) => open,
                none => {
                    let (id, events) = run.host.open_page(&run.plugin.id, &run.wake);
                    none.insert(Open {
                        id,
                        engine: run.host.engine(),
                        page: Page::default(),
                        every,
                        events: Some(events),
                        new: true,
                        changed: BTreeSet::new(),
                        error: false,
                    })
                }
            };
            (open.page, open.every) = (Page { id: open.id, press: run.activation.press, ..page }, every);
            (open.new, open.error) = (true, false);
            run.screen.soon();
        }
        "page.card" => {
            let open = run.screen.page.as_mut().ok_or("page.card: there is no open page")?;
            let id = plain(first).unwrap_or_default();
            let i =
                open.page.cards.iter().position(|c| c.id == id).ok_or_else(|| format!("page.card: there is no card “{}”", clean(&id)))?;
            let mut old = open.page.cards.clone();
            let column = old.remove(i).column;
            let new = card(args.get(1).unwrap_or(&Value::Null), 0, &plugin, &old, &run.pictures).map_err(|e| format!("page.card: {e}"))?;
            let new = Card { id, column, ..new };
            let size = std::slice::from_ref(&new);
            loaded(run, size)?;
            let open = run.screen.page.as_mut().expect("just seen");
            let before = std::mem::replace(&mut open.page.cards[i], new);
            if let Err(e) = one_each(&open.page) {
                open.page.cards[i] = before;
                return Err(format!("page.card: {e}"));
            }
            open.changed.insert(i);
            run.screen.soon();
        }
        _ => {
            let open = run.screen.page.take().ok_or("page.close: there is no open page")?;
            close(&run.host, open.id);
        }
    }
    Ok(Value::Null)
}

/// Files in cards count like those that the plugin reads itself.
fn loaded(run: &mut Run, cards: &[Card]) -> Result<(), String> {
    let (pictures, shaders) = weight(cards);
    run.used.loaded += pictures + shaders;
    if run.used.loaded > api::LOADED { Err(format!("more than {} MB of files at a time", api::LOADED >> 20)) } else { Ok(()) }
}

pub fn close(host: &Host, id: u64) {
    host.forget_page(id);
    if let Some(e) = host.engine().upgrade() {
        e.close_page(crate::ID, id);
    }
}

/// Keep the worker of an open page, and hand it what the user does until the page closes.
pub fn stay(mut run: Run) {
    let Some((mut id, mut events)) = run.screen.page.as_mut().and_then(|p| Some((p.id, p.events.take()?))) else { return };
    let (host, plugin) = (run.host.clone(), run.plugin.clone());
    // What it writes to the log from now on isn't part of the command that opened the page.
    run.screen.write_to(Target::Later {
        engine: host.engine(),
        input: plugin.name().into(),
        source: Source::User,
        private: run.private,
        made: None,
    });
    let (mut waiting, mut ticked) = (VecDeque::new(), Instant::now());
    let error = loop {
        // Closed by the plugin itself, or by what it did last.
        let Some(page) = run.screen.page.as_mut() else { return };
        let every = page.every;
        if let Some(new) = page.events.take() {
            // It closed the page and opened another one. What the user did on the first is over, but if they closed it, that counts for both.
            let gone = waiting.drain(..).chain(events.try_iter()).any(|m| matches!(m, Message::Event(PageEvent::Closed, ..)));
            (id, events) = (page.id, new);
            if gone {
                close(&host, id);
                waiting.push_back(Message::Event(PageEvent::Closed, Activation::default(), Instant::now()));
            }
        }
        if waiting.is_empty() {
            let visible = host.engine().upgrade().is_some_and(|e| e.visible());
            let message = match every.filter(|_| visible) {
                Some(every) => events.recv_timeout(every.saturating_sub(ticked.elapsed())),
                None => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match message {
                Ok(m) => waiting.push_back(m),
                Err(RecvTimeoutError::Timeout) => waiting.push_back(Message::Shown),
                Err(RecvTimeoutError::Disconnected) => break None, // The plugin was switched off or changed.
            }
        }
        waiting.extend(events.try_iter());
        run.activation = Activation::default(); // Only what the user does brings one.
        run.user = None;
        let event = match waiting.pop_front().expect("not empty") {
            Message::Event(event, activation, at) => {
                // Nobody says yes to anything with Escape. The window says that it was that: the page may have changed since.
                let back = matches!(event, PageEvent::Back(_));
                run.user = Some(at).filter(|_| event != PageEvent::Closed && !back);
                run.activation = Activation { token: activation.token.filter(|_| !back), ..activation };
                Some(event)
            }
            Message::Shown if every.is_none() => continue,
            Message::Shown => {
                ticked = Instant::now();
                None // A tick.
            }
        };
        // A slider sends many values. Only the last one counts.
        if let Some(PageEvent::Change { card, field, .. }) = &event
            && waiting
                .iter()
                .any(|m| matches!(m, Message::Event(PageEvent::Change { card: c, field: f, .. }, ..) if c == card && f == field))
        {
            continue;
        }
        let closed = event == Some(PageEvent::Closed);
        if matches!(&event, Some(PageEvent::Change { field, .. }) if field.starts_with(FILE)) {
            continue; // The plugin gets the file when the user sends the form, and never where it is.
        }
        let (name, args) = match event.map_or(Ok(("tick", vec![])), |e| with_files(e).map(arguments)) {
            Ok(all) => all,
            Err(line) => {
                if let Some(p) = run.screen.page.as_mut() {
                    p.show(Some(&line));
                }
                continue;
            }
        };
        run.asked = !closed; // Closed means closed.
        let result = run.event("page", name, args, host.limits());
        run.screen.finish(None);
        if result == Err(Stop::Closed) {
            Stop::Closed.describe(plugin.name()).iter().for_each(|line| run.note(&format!("page: {line}")));
        }
        if closed {
            host.forget_page(id);
            return;
        }
        match result {
            Ok(_) => {
                if let Some(p) = run.screen.page.as_mut().filter(|p| p.error) {
                    p.show(None);
                }
            }
            // The worker is fine and the page too: say what went wrong on top.
            Err(stop @ Stop::Error(_)) => {
                let line = stop.describe(plugin.name()).unwrap_or_default();
                run.note(&format!("page: {line}"));
                if let Some(p) = run.screen.page.as_mut() {
                    p.show(Some(&line));
                }
            }
            Err(Stop::Worker(End::Stopped) | Stop::Closed) => break None,
            Err(stop) => break stop.describe(plugin.name()),
        }
    };
    close(&host, id);
    if let Some(line) = error {
        run.note(&format!("page: {line}"));
        tell_as(&host, &plugin, "its page was open", line, run.private);
    }
}

/// The files that the user has chosen in a form, in place of their paths. The error is for the user.
fn with_files(event: PageEvent) -> Result<PageEvent, String> {
    let PageEvent::Submit { card, values } = event else { return Ok(event) };
    let one = |(id, value): (String, Value)| match id.strip_prefix(FILE) {
        None => Ok((id, value)),
        Some(name) => {
            let path = value.as_str().unwrap_or_default().trim();
            let file = if path.is_empty() { Value::Null } else { crate::files::chosen(&crate::manage::home(path))? };
            Ok((name.to_string(), file))
        }
    };
    Ok(PageEvent::Submit { card, values: values.into_iter().map(one).collect::<Result<_, String>>()? })
}

/// The name of the handler, and what it gets.
fn arguments(event: PageEvent) -> (&'static str, Vec<Value>) {
    match event {
        PageEvent::Tab(n) => ("tab", vec![n.into()]),
        PageEvent::Button(id) | PageEvent::Back(id) => ("button", vec![id.into()]),
        PageEvent::Row { card, row, button } => ("row", vec![row.into(), button.into(), card.into()]),
        PageEvent::Check { card, row, on } => ("check", vec![row.into(), on.into(), card.into()]),
        PageEvent::Select { card, index } => ("select", vec![index.into(), card.into()]),
        PageEvent::Change { card, field, value } => ("change", vec![field.into(), value, card.into()]),
        PageEvent::Submit { card, values } => ("submit", vec![json!(values), card.into()]),
        PageEvent::Key(key) => ("key", vec![key.into()]),
        PageEvent::Closed => ("closed", vec![]),
    }
}
