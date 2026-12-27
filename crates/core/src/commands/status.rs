//! The page `status`: what of the launcher has failed, and the lines of all plugins, wherever else the settings show them.
use super::Own;
use super::page::{button, card};
use crate::config;
use crate::page::{Body, Card, Page, PageEvent, Row};
use crate::settings::{Loaded, keys};
use crate::{Action, Activation, Block, Engine, Icon, Item, Kind, Line, Output, PLUGINS, Source, Status, Tone, lock};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const PROVIDER: &str = super::page::PROVIDER;
pub const COMMAND: &str = "status";
pub const ID: u64 = 2;
pub const OFF: &str = "window.lines_off";
pub const SWITCHES: &str = "lines";
const NONE: &str = "No plugin shows a line now.";
/// A plugin may change its line many times a second. The page shows the newest one this often at most.
const PAUSE: Duration = Duration::from_millis(200);
/// So many rows are seen at once. Among more of them the page has a field to find one.
const FEW: usize = 10;

#[derive(Default)]
pub struct Lines {
    open: Mutex<Option<Open>>,
    drawing: Mutex<Drawing>,
}

/// While the page is open, nothing on it changes its place: the mouse may be on its way to it. What is new comes below.
#[derive(Default)]
struct Open {
    /// The id and the name of each row.
    rows: Vec<(String, String)>,
    /// The troubles that were there at first. They stand above the rows.
    first: Option<Vec<Status>>,
    search: bool,
    /// Why the last button did nothing.
    wrong: Option<String>,
}

#[derive(Default)]
struct Drawing {
    busy: bool,
    again: bool,
}

/// The name that stands in front of the line of a plugin, and what it says.
fn parts(status: &Status) -> (String, String) {
    match status.line.0.as_slice() {
        [name, rest @ ..] if !rest.is_empty() => {
            (name.text.trim().trim_end_matches(':').into(), rest.iter().map(|s| s.text.as_str()).collect())
        }
        _ => (status.id.clone(), status.line.text()),
    }
}

/// The troubles, and then the lines by the name of the plugin.
fn sorted(all: Vec<Status>) -> (Vec<Status>, Vec<Status>) {
    let (troubles, mut lines): (Vec<_>, Vec<_>) = all.into_iter().partition(|s| s.trouble);
    lines.sort_by_cached_key(|s| (parts(s).0.to_lowercase(), s.id.clone()));
    (troubles, lines)
}

fn row(status: &Status, off: &[String]) -> Row {
    let (title, subtitle) = parts(status);
    let row = Row { id: status.id.clone(), title, subtitle, ..Row::default() };
    match status.provider == PLUGINS {
        true => switch(row, off),
        false => row,
    }
}

fn switch(row: Row, off: &[String]) -> Row {
    match off.contains(&row.id) {
        true => Row { note: "Only here".into(), buttons: vec![button("back", "Bring back")], ..row },
        false => Row { buttons: vec![button("out", "Take out")], ..row },
    }
}

/// For the page `settings`: the same as the buttons here, as a switch for each plugin.
pub fn switches(all: Vec<Status>, loaded: &Loaded) -> Vec<Card> {
    let window = &loaded.config.window;
    let lines = sorted(all).1.into_iter().filter(|s| s.provider == PLUGINS);
    let mut rows: Vec<Row> = lines.map(|s| Row { title: parts(&s).0, id: s.id, ..Row::default() }).collect();
    for id in &window.lines_off {
        if !rows.iter().any(|r| r.id == *id) {
            rows.push(Row { id: id.clone(), title: id.clone(), subtitle: "No line now".into(), ..Row::default() });
        }
    }
    rows.iter_mut().for_each(|r| r.on = Some(!window.lines_off.contains(&r.id)));
    let (title, list) = ("Whose line is in the window", Body::List { search: rows.len() > FEW, rows, empty: NONE.into() });
    match window.lines {
        config::Lines::Page => {
            let about = Line::toned("Now all of them are only on the page “status”.", Tone::Dim);
            vec![card("about lines", title, Body::Text(vec![about])), card(SWITCHES, "", list)]
        }
        _ => vec![card(SWITCHES, title, list)],
    }
}

/// Never longer than it was, or the rows below would move down: without the part that says what to type, which is of no use any more.
fn over(line: &Line) -> Line {
    let text = line.text();
    let what = text.split_once(". ").map_or(text.as_str(), |(what, _)| what);
    Line::toned(&format!("Over: {what}"), Tone::Dim)
}

fn page(all: Vec<Status>, off: &[String], open: &mut Open, press: u64) -> Page {
    let (troubles, lines) = sorted(all);
    // At first those that were taken out stand at the end, also when they have nothing to say: here is the way back.
    let (here, out): (Vec<_>, Vec<_>) = lines.iter().map(|s| (s.id.clone(), parts(s).0)).partition(|(id, _)| !off.contains(id));
    for new in here.into_iter().chain(out).chain(off.iter().map(|id| (id.clone(), id.clone()))) {
        if !open.rows.iter().any(|(id, _)| *id == new.0) {
            open.rows.push(new);
        }
    }
    let rows = open.rows.iter().map(|(id, name)| match lines.iter().find(|s| s.id == *id) {
        Some(status) => row(status, off),
        None => switch(Row { id: id.clone(), title: name.clone(), subtitle: "No line now".into(), ..Row::default() }, off),
    });
    let rows: Vec<Row> = rows.collect();

    if open.first.is_none() {
        (open.first, open.search) = (Some(troubles.clone()), rows.len() > FEW);
    }
    let first = open.first.get_or_insert_default();
    let new = troubles.iter().filter(|t| !first.iter().any(|f| f.id == t.id)).map(|t| t.line.clone());
    let new: Vec<Line> = new.chain(open.wrong.iter().map(|w| Line::toned(w, Tone::Warn))).collect();
    let said = first.iter_mut().map(|f| match troubles.iter().find(|t| t.id == f.id) {
        Some(now) => {
            *f = now.clone();
            f.line.clone()
        }
        None => over(&f.line),
    });
    let text = |id: &str, all: Vec<Line>| (!all.is_empty()).then(|| card(id, "", Body::Text(all)));
    let above = text("trouble", said.collect());
    let list = card("lines", "", Body::List { rows, search: open.search, empty: NONE.into() });
    let cards = above.into_iter().chain([list]).chain(text("new", new)).collect();
    Page { id: ID, title: "Status".into(), columns: 1, cards, press, ..Page::default() }
}

impl Own {
    /// From the prompt a page. From a script, a timer or a status bar the lines themselves: nobody is there to look at a page.
    pub fn status(&self, engine: &Engine, press: u64, out: &Output) {
        if press > 0 && matches!(out.source(), Source::User) {
            out.forget();
            let mut open = lock(&self.lines.open);
            self.send_lines(engine, open.insert(Open::default()), press);
            return;
        }
        let (troubles, lines) = sorted(engine.lines());
        let mut all: Vec<Line> = troubles.into_iter().chain(lines).map(|s| s.line).collect();
        if all.is_empty() {
            all.push(Line::plain(NONE));
        }
        out.block(Block::Text(all));
    }

    fn send_lines(&self, engine: &Engine, open: &mut Open, press: u64) {
        engine.page(PROVIDER, page(engine.lines(), &engine.config().window.lines_off, open, press));
    }

    /// Another line, or another setting. Costs nothing while the page is closed.
    pub fn lines_changed(self: &Arc<Self>) {
        if lock(&self.lines.open).is_none() {
            return;
        }
        let mut drawing = lock(&self.lines.drawing);
        drawing.again = true;
        if std::mem::replace(&mut drawing.busy, true) {
            return;
        }
        drop(drawing);
        let own = self.clone();
        let work = move || {
            while own.draw_lines() {
                std::thread::sleep(PAUSE);
            }
        };
        if let Err(e) = std::thread::Builder::new().spawn(work) {
            lock(&self.lines.drawing).busy = false;
            crate::complain(e);
        }
    }

    /// False: there was nothing new.
    fn draw_lines(&self) -> bool {
        let mut drawing = lock(&self.lines.drawing);
        drawing.busy = std::mem::take(&mut drawing.again);
        if !drawing.busy {
            return false;
        }
        drop(drawing);
        if let (Ok(engine), Some(open)) = (self.engine(), &mut *lock(&self.lines.open)) {
            self.send_lines(&engine, open, 0);
        }
        true
    }

    pub fn lines_event(self: &Arc<Self>, engine: &Arc<Engine>, event: PageEvent, activation: &Activation) {
        match event {
            PageEvent::Closed => {
                *lock(&self.lines.open) = None;
                // A change that came just then would have opened it again.
                engine.close_page(PROVIDER, ID);
            }
            PageEvent::Row { row, button: None, .. } => {
                let line = engine.lines().into_iter().find(|s| s.id == row && !s.trouble);
                if let Some((status, action)) = line.and_then(|s| Some((s.clone(), s.action?))) {
                    engine.activate(&item(&status, action), 0, activation.clone());
                }
            }
            PageEvent::Row { row, button: Some(what), .. } => {
                let result = keys::find(OFF).ok_or_else(String::new).and_then(|key| {
                    self.set_list(engine, key, |all| {
                        all.retain(|id| id.as_str() != Some(row.as_str()));
                        if what == "out" {
                            all.push(row.into());
                        }
                        Ok(())
                    })
                });
                if let Some(open) = &mut *lock(&self.lines.open) {
                    open.wrong = result.err().map(|e| crate::sentence(&e));
                }
                self.lines_changed();
            }
            _ => {}
        }
    }
}

/// What `Engine::activate` needs to know of a line.
fn item(status: &Status, action: Action) -> Item {
    Item {
        id: status.id.clone(),
        title: parts(status).0,
        subtitle: String::new(),
        icon: Icon::None,
        kind: Kind::Plugin,
        matched: vec![],
        score: 0,
        action,
        more: vec![],
        choice: Default::default(),
        provider: status.provider.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::tests::{run, start, until};
    use crate::{Event, State};
    use std::time::Instant;

    fn says(name: &str, text: &str) -> Option<(Line, Option<Action>)> {
        let mut line = Line::toned(&format!("{name}: "), Tone::Dim);
        line.0.extend(Line::plain(text).0);
        Some((line, Some(Action::Run("echo tapped".into()))))
    }

    fn rows(page: &Page) -> Vec<Row> {
        let list = page.cards.iter().find_map(|c| if let Body::List { rows, .. } = &c.body { Some(rows.clone()) } else { None });
        list.unwrap()
    }

    /// "Rain dry [out]", one after the other.
    fn shown(page: &Page) -> String {
        let one = |r: &Row| format!("{} {} [{}]", r.title, r.subtitle, r.buttons.iter().map(|b| b.id.as_str()).collect::<String>());
        rows(page).iter().map(one).collect::<Vec<_>>().join(", ")
    }

    fn said(page: &Page) -> String {
        let all = page.cards.iter().find_map(|c| if let Body::Text(all) = &c.body { Some(all) } else { None });
        all.into_iter().flatten().map(Line::text).collect::<Vec<_>>().join(" / ")
    }

    /// Which cards there are, from above.
    fn cards(page: &Page) -> String {
        page.cards.iter().map(|c| c.id.as_str()).collect::<Vec<_>>().join(" ")
    }

    fn pages(events: &async_channel::Receiver<Event>) -> impl Iterator<Item = Arc<Page>> {
        std::iter::from_fn(|| events.try_recv().ok()).filter_map(|e| if let Event::Page(p) = e { Some(p) } else { None })
    }

    #[test]
    fn follows_while_it_is_open() {
        let (_dir, engine, events, commands) = start();
        let newest = |fits: &dyn Fn(&Page) -> bool| {
            let mut found = None;
            until("no such page", || {
                found = pages(&events).filter(|p| fits(p)).last();
                found.is_some()
            });
            found.unwrap()
        };
        let open = |press| engine.launch("status", Source::User, Activation { press, ..Activation::default() }).unwrap();
        open(3);
        let p = newest(&|_| true);
        assert_eq!((p.id, p.press, rows(&p).len(), said(&p).as_str()), (ID, 3, 0, ""));
        engine.status(PLUGINS, "z", says("Rain", "dry"));
        engine.status(PLUGINS, "a", says("todo", "2 open"));
        engine.status(PLUGINS, "b", says("Cricket", "120/4"));
        newest(&|p| rows(p).len() == 3);
        open(4);
        let p = newest(&|p| p.press == 4);
        assert_eq!(shown(&p), "Cricket 120/4 [out], Rain dry [out], todo 2 open [out]");
        engine.trouble("backup", Some(Line::plain("The backup of today failed")));
        let p = newest(&|p| !said(p).is_empty());
        assert_eq!((said(&p).as_str(), cards(&p).as_str()), ("The backup of today failed", "lines new"), "the rows stay where they are");
        engine.trouble("backup", None);
        newest(&|p| said(p).is_empty());

        // Out, and back. It is a setting like any other.
        let press = |p: &Page, row: &str, button: Option<&str>| {
            engine.page_event(p, PageEvent::Row { card: "lines".into(), row: row.into(), button: button.map(String::from) });
        };
        press(&p, "z", Some("out"));
        newest(&|p| shown(p) == "Cricket 120/4 [out], Rain dry [back], todo 2 open [out]");
        assert_eq!(engine.config().window.lines_off, ["z"]);
        engine.status(PLUGINS, "z", None);
        newest(&|p| shown(p) == "Cricket 120/4 [out], Rain No line now [back], todo 2 open [out]");
        open(5);
        newest(&|p| shown(p) == "Cricket 120/4 [out], todo 2 open [out], z No line now [back]");
        assert_eq!(run(&engine, "undo").0, State::Done);
        newest(&|p| shown(p).ends_with("z No line now [out]"));
        open(6);
        let p = newest(&|p| rows(p).len() == 2);
        press(&p, "a", Some("out"));
        let p = newest(&|p| shown(p).ends_with("todo 2 open [back]"));
        press(&p, "a", Some("back"));
        newest(&|p| shown(p).ends_with("todo 2 open [out]"));
        assert!(engine.config().window.lines_off.is_empty());

        // Enter does what the line does.
        press(&p, "b", None);
        press(&p, "gone", None);
        until("nothing ran", || engine.log(None, 9).iter().any(|e| e.input == "echo tapped" && e.text() == "tapped"));

        // Closed is closed.
        engine.page_event(&p, PageEvent::Closed);
        until("still open", || lock(&commands.0.lines.open).is_none() && !lock(&commands.0.lines.drawing).busy);
        pages(&events).count();
        engine.status(PLUGINS, "b", says("Cricket", "121/4"));
        assert!(!lock(&commands.0.lines.drawing).busy);
        assert_eq!(pages(&events).count(), 0);
    }

    /// The mouse rests on a button while lines and troubles come and go.
    #[test]
    fn nothing_moves_while_it_is_open() {
        let line = |id: &str, text: &str| {
            let (line, action) = says(id, text).unwrap();
            Status { provider: PLUGINS.into(), id: id.into(), line, action, trouble: false, nth: 0 }
        };
        let trouble = |id: &str, text: &str| Status { trouble: true, line: Line::plain(text), ..line(id, "") };
        let mut open = Open::default();
        let all: Vec<_> = (10..20).map(|i| line(&format!("p{i}"), "0")).chain([trouble("backup", "It failed")]).collect();
        let first = page(all.clone(), &[], &mut open, 1);
        assert_eq!((cards(&first).as_str(), said(&first).as_str()), ("trouble lines", "It failed"));
        let place = |p: &Page, id: &str| rows(p).iter().position(|r| r.id == id);
        // One comes further up and one ends, one is taken out, and there is a second trouble instead of the first.
        let mut now = all.clone();
        now.retain(|s| !["p11", "backup"].contains(&s.id.as_str()));
        now.extend([line("a", "new"), trouble("settings", "A mistake")]);
        let then = page(now, &["p12".into()], &mut open, 0);
        assert!((10..20).all(|i| place(&then, &format!("p{i}")) == Some(i - 10)) && place(&then, "a") == Some(10));
        assert_eq!((cards(&then).as_str(), said(&then).as_str()), ("trouble lines new", "Over: It failed"));
        let long = "There is a mistake in the settings. “config” shows it";
        assert_eq!(over(&Line::plain(long)).text(), "Over: There is a mistake in the settings");
        assert!(then.cards.iter().all(|c| !matches!(c.body, Body::List { search: true, .. })), "a field above them would move them too");
        // Another word of the same trouble stays in its place. Opened anew, all is as new.
        let again = page(vec![trouble("backup", "It failed twice")], &[], &mut open, 0);
        assert_eq!((said(&again).as_str(), rows(&again).len()), ("It failed twice", 11));
        assert_eq!(rows(&page(vec![line("a", "new")], &[], &mut Open::default(), 2)).len(), 1);
    }

    /// 84 plugins, and one that counts as quickly as it can.
    #[test]
    fn a_busy_line() {
        let (_dir, engine, events, commands) = start();
        (0..84).for_each(|i| engine.status(PLUGINS, &format!("p{i}"), says(&format!("Plugin {i}"), "0")));
        let count = |n: i32| (0..n).for_each(|i| engine.status(PLUGINS, "p7", says("Plugin 7", &i.to_string())));
        let news = || std::iter::from_fn(|| events.try_recv().ok()).filter(|e| matches!(e, Event::Status(_))).count();
        assert_eq!(news(), 84);
        // Nobody sees it: the window hears nothing, and no page is made.
        count(10_000);
        assert_eq!(news(), 0);
        assert!(!lock(&commands.0.lines.drawing).busy);
        // Where the window shows it, it hears of each, but not of one that the user has taken out.
        let set = |change: &dyn Fn(&mut crate::config::Window)| {
            let mut config = crate::config::Config::clone(&engine.config());
            change(&mut config.window);
            engine.set_config(config);
        };
        set(&|w| w.lines = crate::config::Lines::Log);
        let all = std::iter::from_fn(|| events.try_recv().ok()).find_map(|e| if let Event::Status(all) = e { Some(all) } else { None });
        assert_eq!(all.unwrap()[7].line.text(), "Plugin 7: 9999", "the newest, although it wasn't told");
        count(10);
        assert_eq!(news(), 10);
        set(&|w| w.lines_off = vec!["p7".into()]);
        assert_eq!(news(), 1);
        count(10);
        assert_eq!(news(), 0);
        engine.status(PLUGINS, "p7", None);
        assert_eq!(news(), 1);

        engine.launch("status", Source::User, Activation { press: 1, ..Activation::default() }).unwrap();
        until("no page", || pages(&events).count() > 0);
        let start = Instant::now();
        while start.elapsed() < PAUSE * 3 {
            count(100);
        }
        let mut last = None;
        let mut all = 0;
        until("the last one is missing", || {
            pages(&events).for_each(|p| (last, all) = (Some(p), all + 1));
            last.as_ref().is_some_and(|p| rows(p).iter().any(|r| r.id == "p7" && r.subtitle == "99"))
        });
        assert!(all as u128 <= 3 + start.elapsed().as_millis() / PAUSE.as_millis(), "{all} pages");
        let p = last.unwrap();
        assert!(matches!(&p.cards[0].body, Body::List { rows, search: true, .. } if rows.len() == 84));
    }

    /// `launcher run --wait status`, or a timer.
    #[test]
    fn for_a_script() {
        let (_dir, engine, events, _) = start();
        assert_eq!(run(&engine, "status"), (State::Done, NONE.into()));
        engine.status(PLUGINS, "z", says("Rain", "dry"));
        engine.status(PLUGINS, "b", says("Cricket", "120/4"));
        engine.trouble("backup", Some(Line::plain("The backup of today failed")));
        assert_eq!(run(&engine, "status").1, "The backup of today failed\nCricket: 120/4\nRain: dry");
        let timer = Source::Timer;
        let out = engine.launch("status", timer, Activation { press: 1, ..Activation::default() }).unwrap();
        assert!(out.0.wait(Duration::from_secs(5)).unwrap().text().contains("Rain"));
        assert_eq!(pages(&events).count(), 0);
        // A plugin may show what came from a private line, and nobody marks that.
        assert!(engine.log(None, 9).is_empty() && engine.history(9).is_empty(), "{:?}", engine.log(None, 9));
    }
}
