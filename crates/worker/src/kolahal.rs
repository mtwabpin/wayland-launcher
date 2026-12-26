//! Runs shared plugins of Kolahal (https://github.com/mtwabpin/kolahal), an Android launcher under the GPL-3.0-or-later. Its guide
//! describes what a plugin finds; this is written after it, over the functions that every plugin of this launcher has, and inside the same
//! sandbox.
//!
//! The model of a run is another one. Our plugins are loaded once and register functions. There, the whole file is one run: a typed line, a
//! timer, and each tap runs it again, with `args` and `event` saying what happened, and what it shows with `page.show` takes the place of
//! what was there. So each run here gets a fresh Lua or JavaScript, and what lives longer (the open page, what its buttons do, what was
//! typed into a form) is kept in Rust.
//!
//! The header of the plugin became a manifest in `plugins/kolahal.rs`. The launcher checks each request against that, whatever happens
//! here.
mod calls;
mod cards;
mod clock;
mod forms;
mod js;
mod log;
mod lua;
mod marks;
mod screen;
mod values;

use crate::{Fault, request};
use cards::{Action, Around, View, What};
use launcher_wire::{Event, Start};
use log::{Entry, Log};
use screen::Screen;
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use values::{number, some, text, words};

/// Pages that lie one over another.
const DEEP: usize = 4;
/// Of the command that opens a page, see `plugins/kolahal.rs`.
const GUI: &str = "gui";

/// What the launcher read from the plugin's first lines.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Header {
    id: String,
    title: String,
    /// The names of `@uses`.
    uses: Vec<String>,
    /// Those that are here, and that the user allows.
    allowed: Vec<String>,
    notify: bool,
    secrets: Vec<String>,
    widget: Option<String>,
    page: Option<String>,
    options: Vec<Choice>,
    times: Vec<String>,
    /// The names of `@on`.
    events: Vec<String>,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct Choice {
    name: String,
    default: String,
    choices: Vec<String>,
}

/// Asks the launcher.
fn host(name: &str, mut args: Vec<Value>) -> Result<Value, String> {
    args.insert(0, name.into());
    let answer = request(Value::from(args).to_string().as_bytes())?;
    serde_json::from_slice(&answer).map_err(|e| e.to_string())
}

/// What a plugin's function calls come to: a name and values, and a value or an error.
type Native = Rc<dyn Fn(&str, &[Value]) -> Result<Value, String>>;

/// One run of the plugin.
#[derive(Default)]
struct Run {
    /// `page.show` opens a page, because the user asked for one.
    page: bool,
    /// The page that shows is the plugin's widget.
    widget: bool,
    /// It has the values of a form, which `form.error` can refuse.
    values: bool,
    shown: Option<Shown>,
    /// It called `page.show`, whether a page opens or not.
    offered: bool,
    /// By `form.error`: the field and the message.
    refused: Option<(String, String)>,
    /// Goes to the store when the run is done: see `rss.fresh`.
    seen: Vec<(String, Value)>,
    /// What it asked for and this launcher doesn't have: why, and which functions.
    lacks: BTreeMap<&'static str, BTreeSet<String>>,
    /// Why `web.open` didn't open a link, the first time.
    unopened: Option<String>,
}

/// A page as the plugin described it.
struct Shown {
    what: Value,
    widget: bool,
    turned: BTreeSet<String>,
    /// The first line that a tap wrote, when it showed no new page.
    notice: String,
    /// When a widget with `refresh` runs again.
    next: Option<f64>,
    /// See `Run::lacks`, as lines.
    lacks: String,
}
impl Shown {
    fn new(what: Value, widget: bool) -> Shown {
        let next = number(&what["refresh"]).filter(|_| widget).map(|s| clock::now() + s.clamp(10.0, 3600.0));
        Shown { what, widget, turned: BTreeSet::new(), notice: String::new(), next, lacks: String::new() }
    }
}

/// A form over the page, or over the log.
struct Open {
    form: forms::Form,
    action: Action,
    typed: Value,
    problems: Vec<(String, String)>,
}

struct State {
    header: Header,
    /// The plugin is written in JavaScript.
    js: bool,
    run: Run,
    log: Log,
    pages: Vec<Shown>,
    form: Option<Open>,
    /// What shows now, for what its buttons do.
    view: View,
    screen: Option<Screen>,
}

enum Live {
    Lua(lua::State),
    Js(js::State),
}

pub struct Engine {
    js: bool,
    mem: usize,
    file: String,
    source: String,
    options: Value,
    state: Rc<RefCell<State>>,
    /// Kept only while the plugin has a screen, whose functions live in it.
    live: RefCell<Option<Live>>,
}

/// What a run gets.
#[derive(Clone, Default)]
struct Given {
    args: Vec<String>,
    event: Value,
}
impl Given {
    fn new(args: &str, event: Value) -> Given {
        Given { args: words(args), event }
    }
}

/// Runs that nobody typed: “every” and “at-07-30” are the timers from the header, see `plugins/kolahal.rs`.
fn by_itself(name: &str, first: &Value, times: &[String]) -> Given {
    match name {
        "every" => Given::new("", json!({ "name": "every" })),
        "start" => Given::new("", json!({ "name": "boot", "uptime": null })),
        "schedule" => Given::new(&text(&first["data"]["args"]), json!({ "name": "schedule", "id": first["name"], "at": first["at"] })),
        name => {
            let time = name.strip_prefix("at-").unwrap_or(name).replace('-', ":");
            Given::new("", json!({ "name": "at", "time": time, "times": times }))
        }
    }
}

/// `Run::lacks`, as lines.
fn missing(lacks: BTreeMap<&'static str, BTreeSet<String>>) -> String {
    let line = |(why, names): (&str, BTreeSet<String>)| {
        let names: Vec<String> = names.into_iter().collect();
        format!("{} {} work here: {why}", names.join(", "), if names.len() == 1 { "doesn't" } else { "don't" })
    };
    lacks.into_iter().map(line).collect::<Vec<_>>().join("\n")
}

impl Engine {
    pub fn new(js: bool, mem: usize, start: Start) -> Engine {
        let header = Header::deserialize(&start.kolahal).unwrap_or_default();
        let mut options = serde_json::Map::new();
        for o in &header.options {
            // Always text, and only one of the choices.
            let set = some(&start.settings[&o.name]).map(text).filter(|v| o.choices.is_empty() || o.choices.contains(v));
            options.insert(o.name.clone(), set.unwrap_or_else(|| o.default.clone()).into());
        }
        let state =
            State { header, js, run: Run::default(), log: Log::default(), pages: vec![], form: None, view: View::default(), screen: None };
        let state = Rc::new(RefCell::new(state));
        Engine { js, mem, file: start.file, source: start.source, options: options.into(), state, live: RefCell::default() }
    }

    pub fn call(&self, e: &Event) -> Result<Value, Fault> {
        let first = e.args.first().unwrap_or(&Value::Null);
        let typed = || values::items(first).iter().map(text).collect::<Vec<String>>();
        let run = |given: Given| self.run(given, Run::default());
        match (e.kind.as_str(), e.name.as_str()) {
            ("command", GUI) => self.gui(typed())?,
            // Its screen opens at once, as in Kolahal. A page needs `gui`.
            ("command", _) => {
                let screen = self.state.borrow().header.uses.iter().any(|u| u == "tty");
                self.run(Given { args: typed(), event: Value::Null }, Run { page: screen, ..Run::default() })?;
            }
            ("timer", _) | ("event", "start" | "schedule") => {
                let given = by_itself(&e.name, first, &self.state.borrow().header.times);
                run(given)?;
            }
            // Enter on a line of the log.
            ("event", "activate") => {
                let action = Action {
                    what: What::Run(text(&first["args"])),
                    label: text(&first["label"]),
                    form: some(&first["form"]).cloned(),
                    danger: first["danger"] == true,
                    above: false,
                };
                self.tap(action)?;
            }
            ("page", name) => self.page(name, &e.args)?,
            (kind, name) => return Err(Fault::Error(format!("no handler for the {kind} “{name}”"))),
        }
        Ok(Value::Null)
    }

    /// `gui days-since`: its page, or its widget as a page.
    fn gui(&self, typed: Vec<String>) -> Result<(), Fault> {
        let (args, given, run) = {
            let s = self.state.borrow();
            let page = s.header.page.is_some() || self.source.contains("page.show");
            let widget = !page && s.header.widget.is_some();
            let args = if typed.is_empty() { words(s.header.page.as_deref().unwrap_or_default()) } else { typed };
            let event = if widget { json!({ "name": "widget" }) } else { Value::Null };
            (args, event, Run { page: !widget, widget, ..Run::default() })
        };
        self.run(Given { args, event: given }, run)?;
        self.shown(false)
    }

    /// Runs the plugin once, from its first line to its last.
    fn run(&self, given: Given, run: Run) -> Result<(), Fault> {
        // The run before is over, and with it its memory.
        self.live.take();
        {
            let mut s = self.state.borrow_mut();
            (s.run, s.log, s.screen) = (run, Log::default(), None);
        }
        let state = self.state.clone();
        // What a plugin leaves behind can still run while its language ends (`__gc`). Then nobody listens any more.
        let native: Native = Rc::new(move |name, args| match state.try_borrow_mut() {
            Ok(mut s) => s.call(name, args),
            Err(_) => Err("the run is over".into()),
        });
        let result = match self.js {
            false => lua::State::new(self.mem, native, &given, &self.options)
                .and_then(|l| l.run(&self.file, &self.source).map(|said| (said, Live::Lua(l)))),
            true => js::State::new(self.mem, native, &given, &self.options)
                .and_then(|l| l.run(&self.file, &self.source).map(|said| (said, Live::Js(l)))),
        };
        let mut s = self.state.borrow_mut();
        let mut lacks = missing(std::mem::take(&mut s.run.lacks));
        if let Some(why) = s.run.unopened.take() {
            lacks.extend((!lacks.is_empty()).then_some('\n'));
            lacks += &format!("Not every link was opened: {why}");
        }
        let (said, live) = result.map_err(|e| {
            // What it wrote before an error helps to find it, and what isn't here is often the reason.
            drop(s.log.flush());
            match e {
                Fault::Error(e) if !lacks.is_empty() => Fault::Error(format!("{e}. {}", lacks.replace('\n', ". "))),
                e => e,
            }
        })?;
        // Many end with `return page.show(…)`, and whether a page came is nothing to tell the user.
        let about_page = |said: &String| s.run.offered && (said == "true" || said == "false");
        if let Some(said) = said.filter(|said| given.event["name"] != "widget" && !about_page(said)) {
            s.log.add(Entry::new(said, ""));
        }
        // A run that nobody waits for says nothing about it. `plugin info` does.
        if let Some(page) = &mut s.run.shown {
            page.lacks = lacks;
        } else if !lacks.is_empty() && given.event.is_null() {
            s.log.add(Entry { blocks: vec![("text", vec![lacks.into(), "dim".into()])], ..Entry::default() });
        }
        s.log.flush().map_err(Fault::Error)?;
        for (key, seen) in std::mem::take(&mut s.run.seen) {
            host("store.set", vec![key.into(), seen]).map_err(Fault::Error)?;
        }
        if s.screen.is_some() {
            drop(s);
            self.live.replace(Some(live));
            self.open_screen()?;
        }
        Ok(())
    }

    /// After a run that a page waits for. `above`: it goes over the one that shows.
    fn shown(&self, above: bool) -> Result<(), Fault> {
        let mut s = self.state.borrow_mut();
        let s = &mut *s;
        if s.screen.is_some() {
            return Ok(());
        }
        s.form = None;
        match s.run.shown.take() {
            Some(new) => {
                if s.pages.len() >= DEEP || !above {
                    s.pages.pop();
                }
                s.pages.push(new);
            }
            None => match s.pages.last_mut() {
                Some(page) => page.notice = s.log.first().unwrap_or_default(),
                // Nothing to show: then what it wrote is the page.
                None => {
                    let said = cards::pieces(s.log.text());
                    let said = if s.log.first().is_some() { said } else { json!([{ "text": "Nothing to show", "tone": "dim" }]) };
                    let mut view = View { title: s.header.title.clone(), ..View::default() };
                    view.put("", json!({ "text": said }));
                    return s.open(view);
                }
            },
        }
        s.draw()
    }

    fn page(&self, name: &str, args: &[Value]) -> Result<(), Fault> {
        if self.live.borrow().is_some() {
            return self.on_screen(name, args);
        }
        let get = |i: usize| args.get(i).unwrap_or(&Value::Null);
        let id = match name {
            "button" => text(get(0)),
            // A button in the row, or the row itself.
            "row" => text(some(get(1)).unwrap_or(get(0))),
            "check" => text(get(0)),
            "tab" => {
                let view = number(get(0)).and_then(|n| self.state.borrow().view.views.get(n as usize).cloned());
                return view.map_or(Ok(()), |a| self.tap(a));
            }
            "submit" => return self.submit(get(0).clone()),
            "tick" => return self.tick(),
            _ => return Ok(()),
        };
        if id == "save" {
            return self.submit(Value::Null);
        }
        let chosen = |s: &State| s.form.as_ref()?.form.chosen(id.strip_prefix("choice")?.parse().ok()?);
        let chosen = chosen(&self.state.borrow());
        if let Some(values) = chosen {
            return self.save(values);
        }
        let action = self.state.borrow().view.action(&id).cloned();
        action.map_or(Ok(()), |a| self.tap(a))
    }

    fn tap(&self, action: Action) -> Result<(), Fault> {
        match &action.what {
            What::Link(url) => host("open", vec![url.as_str().into()]).map(drop).map_err(Fault::Error),
            What::Turn(card) => {
                let mut s = self.state.borrow_mut();
                if let Some(page) = s.pages.last_mut()
                    && !page.turned.remove(card)
                {
                    page.turned.insert(card.clone());
                }
                s.draw()
            }
            What::Back => {
                let mut s = self.state.borrow_mut();
                if s.form.take().is_none() {
                    s.pages.pop();
                }
                s.draw()
            }
            What::Run(args) => {
                if action.form.is_some() {
                    let form = forms::Form::read(&action).map_err(Fault::Error)?;
                    let mut s = self.state.borrow_mut();
                    s.form = Some(Open { form, action, typed: Value::Null, problems: vec![] });
                    return s.draw();
                }
                self.act(&action, &args.clone(), None)
            }
        }
    }

    /// The user is done with a form.
    fn submit(&self, typed: Value) -> Result<(), Fault> {
        let checked = {
            let mut s = self.state.borrow_mut();
            let Some(open) = &mut s.form else { return Ok(()) };
            let checked = open.form.check(&typed, clock::now() as i64);
            open.typed = typed;
            open.problems = checked.as_ref().err().cloned().unwrap_or_default();
            if checked.is_err() {
                return s.draw();
            }
            checked
        };
        checked.map_or(Ok(()), |values| self.save(values))
    }
    fn save(&self, values: Value) -> Result<(), Fault> {
        let action = self.state.borrow().form.as_ref().map(|f| f.action.clone());
        let Some(action) = action else { return Ok(()) };
        let What::Run(args) = &action.what else { return Ok(()) };
        self.act(&action, args, Some(values))
    }

    /// The new run that a tap starts.
    fn act(&self, action: &Action, args: &str, values: Option<Value>) -> Result<(), Fault> {
        let (on_page, widget) = {
            let s = self.state.borrow();
            (!s.pages.is_empty(), s.pages.last().is_some_and(|p| p.widget))
        };
        let mut event = json!({ "name": if on_page && !widget { "page" } else { "action" } });
        if !action.label.is_empty() {
            event["label"] = action.label.as_str().into();
        }
        if widget {
            event["widget"] = true.into();
        }
        let run = Run { page: on_page, widget, values: values.is_some(), ..Run::default() };
        if let Some(values) = values {
            event["values"] = values;
        }
        self.run(Given::new(args, event), run)?;
        let mut s = self.state.borrow_mut();
        let refused = s.run.refused.take();
        if let (Some(open), Some(problem)) = (&mut s.form, refused) {
            open.problems = vec![problem];
            return s.draw();
        }
        if !on_page {
            // The form was over the log, where the answer is now.
            return if s.form.take().is_some() { host("page.close", vec![]).map(drop).map_err(Fault::Error) } else { Ok(()) };
        }
        drop(s);
        self.shown(action.above)
    }

    fn tick(&self) -> Result<(), Fault> {
        let due = |p: &Shown| p.next.is_some_and(|t| t <= clock::now());
        if self.state.borrow().form.is_some() {
            return Ok(()); // Drawn again, it would lose what was typed since.
        }
        if self.state.borrow().pages.last().is_some_and(due) {
            self.run(Given::new("", json!({ "name": "widget" })), Run { widget: true, ..Run::default() })?;
            return self.shown(false);
        }
        self.state.borrow_mut().draw()
    }

    // ---------- tty.screen ----------

    fn open_screen(&self) -> Result<(), Fault> {
        let open = self.on("start", vec![])?;
        let mut s = self.state.borrow_mut();
        s.log.flush().map_err(Fault::Error)?;
        let Some(screen) = s.screen.as_mut().filter(|_| open) else { return Ok(()) };
        screen.open = true;
        let mut page = json!({
            "title": screen.title, "screen": true,
            "cards": [{ "id": screen::CARD, "grid": cards::pieces(screen.lines()) }],
        });
        if screen.fps > 0.0 {
            page["every"] = (1.0 / screen.fps).max(0.034).into();
        }
        host("page.open", vec![page]).map(drop).map_err(Fault::Error)
    }

    /// Calls a function of the screen. False: it wants to close.
    fn on(&self, name: &str, args: Vec<Value>) -> Result<bool, Fault> {
        if let Some(s) = &mut self.state.borrow_mut().screen {
            s.rest();
        }
        match &*self.live.borrow() {
            Some(Live::Lua(l)) => l.on(name, &args),
            Some(Live::Js(j)) => j.on(name, &args),
            None => Ok(true),
        }
    }

    fn on_screen(&self, name: &str, args: &[Value]) -> Result<(), Fault> {
        // Each event has an entry of its own in the log, if it writes at all.
        self.state.borrow_mut().log = Log::default();
        let get = |i: usize| args.get(i).unwrap_or(&Value::Null);
        let stay = match name {
            "tick" => {
                let now = clock::now();
                let (since, step) = {
                    let mut s = self.state.borrow_mut();
                    let Some(screen) = &mut s.screen else { return Ok(()) };
                    let times = ((now - screen.start) * 1000.0, (now - screen.last) * 1000.0);
                    screen.last = now;
                    times
                };
                self.on("frame", vec![(since as i64).into(), (step as i64).into()])?
            }
            "key" => {
                let key = text(get(0));
                self.on("key", vec![if key == "backspace" { "delete".into() } else { key }.into()])?
            }
            // The number of the cell, line by line.
            "select" => {
                let n = number(get(0)).unwrap_or(0.0) as usize;
                self.on("tap", vec![(n % screen::COLS).into(), (n / screen::COLS).into()])?
            }
            "closed" => {
                let _ = self.on("stop", vec![]);
                self.live.take();
                return self.state.borrow_mut().log.flush().map_err(Fault::Error);
            }
            _ => true,
        };
        let mut s = self.state.borrow_mut();
        s.log.flush().map_err(Fault::Error)?;
        if !stay {
            drop(s);
            let _ = self.on("stop", vec![]);
            self.live.take();
            self.state.borrow_mut().log.flush().map_err(Fault::Error)?;
            return host("page.close", vec![]).map(drop).map_err(Fault::Error);
        }
        let Some(screen) = &s.screen else { return Ok(()) };
        host("page.card", vec![screen::CARD.into(), json!({ "grid": cards::pieces(screen.lines()) })]).map(drop).map_err(Fault::Error)
    }
}

impl State {
    /// Shows the form, or the page on top.
    fn draw(&mut self) -> Result<(), Fault> {
        // A page above another one has cards of its own.
        let under = if self.pages.len() > 1 { format!("{}-", self.pages.len()) } else { String::new() };
        let mut view = View { under, ..View::default() };
        if let Some(open) = &self.form {
            view = open.form.view(&open.typed, &open.problems);
        } else if let Some(page) = self.pages.last() {
            let around = Around { now: clock::now() as i64, turned: &page.turned, zone: &calls::zone };
            if page.widget {
                let kind = self.header.widget.clone().unwrap_or_default();
                view.widget(&page.what, &kind, &self.header.title, &around).map_err(Fault::Error)?;
            } else {
                view.page(&page.what, &around).map_err(Fault::Error)?;
            }
            if !page.notice.is_empty() {
                view.put("", json!({ "text": page.notice, "tone": "accent" }));
                // What the tap did is read first.
                view.cards.rotate_right(1);
            }
            if !page.lacks.is_empty() {
                view.put("", json!({ "text": page.lacks, "tone": "dim" }));
            }
            if self.pages.len() > 1 {
                view.button(Action { what: What::Back, label: "Back".into(), form: None, danger: false, above: false }, "normal");
            }
        } else {
            return host("page.close", vec![]).map(drop).map_err(Fault::Error);
        }
        self.open(view)
    }

    fn open(&mut self, view: View) -> Result<(), Fault> {
        let mut page = json!({
            "title": view.title, "cards": view.cards, "buttons": view.buttons, "tabs": view.tabs, "tab": view.tab,
        });
        if let Some(every) = view.every {
            page["every"] = every.into();
        }
        self.view = view;
        host("page.open", vec![page]).map(drop).map_err(Fault::Error)
    }
}

/// The globals of a run, the same in both languages.
fn globals(given: &Given, options: &Value) -> BTreeMap<&'static str, Value> {
    BTreeMap::from([
        ("args", json!(given.args)),
        ("argline", given.args.join(" ").into()),
        ("event", given.event.clone()),
        ("options", options.clone()),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_that_nobody_typed() {
        let times = ["07:30".to_string(), "19:00".into()];
        let run = |name: &str, first: Value| {
            let g = by_itself(name, &first, &times);
            (g.args, g.event)
        };
        assert_eq!(run("every", Value::Null), (vec![], json!({ "name": "every" })));
        assert_eq!(run("at-07-30", Value::Null), (vec![], json!({ "name": "at", "time": "07:30", "times": ["07:30", "19:00"] })));
        let planned = json!({ "name": "round", "at": 1_800_000_000, "data": { "args": "done \"two words\"" } });
        let event = json!({ "name": "schedule", "id": "round", "at": 1_800_000_000 });
        assert_eq!(run("schedule", planned), (vec!["done".into(), "two words".into()], event));
        assert_eq!(run("start", Value::Null).1["name"], "boot");
    }
}
