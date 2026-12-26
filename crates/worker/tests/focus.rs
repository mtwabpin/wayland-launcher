//! Pages of plugins made for Kolahal with the keyboard: a real plugin, and the window's own rules for the focus. Without them a test presses what it
//! looks for by its label, and doesn't notice that the user's focus is somewhere else.
mod common;
#[allow(dead_code)]
#[path = "../../ui/src/page/fit.rs"]
mod fit;
#[allow(dead_code)]
#[path = "../../ui/src/page/same.rs"]
mod same;
/// Where things are. Here all of the page is in sight.
#[allow(dead_code)]
mod sight {
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Side {
        Here,
        Above,
        Below,
    }
}
#[allow(dead_code)]
#[path = "../../ui/src/page/state.rs"]
mod state;
use common::{Launcher, folder};
use launcher_core::Event;
use launcher_core::page::{Body, PageEvent};
use launcher_plugins::Http;
use sight::Side;
use state::{Did, State, Stop};

/// An open page as the window has it.
struct Window {
    l: Launcher,
    state: State,
}

impl Window {
    fn open(source: &str) -> Window {
        let l = Launcher::new(folder(), Http::default());
        let dir = l.dir.join("launcher/plugins/tides");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tides.lua"), source).unwrap();
        l.run("plugin reload");
        l.text("plugin allow tides");
        l.engine.submit("gui tides").unwrap();
        let mut state = State::new(l.wait(new_page));
        state.choose(&|_| Side::Here);
        Window { l, state }
    }
    fn key(&mut self, key: &str) -> Option<PageEvent> {
        match self.state.key(false, false, key, &|_| Side::Here) {
            Did::Send(event) => Some(event),
            _ => None,
        }
    }
    /// Send it, and show the page that comes of it.
    fn send(&mut self, event: PageEvent) {
        self.show(event, true);
    }
    /// `answer`: to something that the user has just pressed. Otherwise the page comes by itself, as each second with a clock.
    fn show(&mut self, event: PageEvent, answer: bool) {
        self.l.engine.page_event(&self.state.page, event);
        self.state.replace(self.l.wait(new_page), answer);
        self.state.choose(&|_| Side::Here);
    }
    fn enter(&mut self) {
        let event = self.key("enter").unwrap_or_else(|| panic!("Enter does nothing at {}", self.at()));
        self.send(event);
    }
    /// Press the button of the page with this label, with a click. The focus goes there too, as in the window.
    fn click(&mut self, label: &str) {
        let n = self.state.page.buttons.iter().position(|b| b.label == label).unwrap_or_else(|| panic!("no button {label}"));
        self.state.focus = Some(Stop::Button(n));
        self.enter();
    }
    fn focus_row(&mut self, title: &str) {
        self.state.focus = Some(self.row(title));
    }
    fn row(&self, title: &str) -> Stop {
        let find = |(c, card): (usize, &launcher_core::page::Card)| match &card.body {
            Body::List { rows, .. } => rows.iter().position(|r| r.title == title).map(|r| Stop::Row(c, r)),
            _ => None,
        };
        self.state.page.cards.iter().enumerate().find_map(find).unwrap_or_else(|| panic!("no row {title}"))
    }
    /// What the user sees as chosen.
    fn at(&self) -> String {
        let page = &self.state.page;
        let row = |c: usize, r: usize| match &page.cards[c].body {
            Body::List { rows, .. } => &rows[r],
            _ => unreachable!(),
        };
        match self.state.focus {
            Some(Stop::Field(c, f)) => format!("field {}", self.state.field(c, f).unwrap().label),
            Some(Stop::Row(c, r)) => format!("row {}", row(c, r).title),
            Some(Stop::RowButton(c, r, b)) => format!("{} of {}", row(c, r).buttons[b].label, row(c, r).title),
            Some(Stop::Button(b)) => format!("button {}", page.buttons[b].label),
            other => format!("{other:?}"),
        }
    }
    fn stat(&self) -> String {
        let stat = |c: &launcher_core::page::Card| if let Body::Stat { value, .. } = &c.body { Some(value.clone()) } else { None };
        self.state.page.cards.iter().find_map(stat).unwrap_or_default()
    }
    fn titles(&self) -> Vec<String> {
        let rows = |c: &launcher_core::page::Card| match &c.body {
            Body::List { rows, .. } => rows.iter().map(|r| r.title.clone()).collect(),
            _ => vec![],
        };
        self.state.page.cards.iter().flat_map(rows).collect()
    }
}
fn new_page(event: &Event) -> Option<launcher_core::Page> {
    if let Event::Page(page) = event { Some(launcher_core::Page::clone(page)) } else { None }
}

/// Asks for something from a button and from a row, in a page whose first card is a list, as the form's own page may have one.
const ASKS: &str = r#"-- @title Tides
-- @page all
local saved = store.get("saved") or "nothing"
if event and event.values then
  saved = json.encode(event.values)
  store.set("saved", saved)
end
local fields = { title = "How high", button = "Save", fields = { { name = "metres", label = "Metres", kind = "text" }, { name = "where", label = "Where", kind = "text", optional = true } } }
local which = { title = "Which one", fields = { { name = "coast", label = "Coast", kind = "choice", choices = { "North", "East", "South", "West" } } } }
local rows = {}
for i, name in ipairs { "Morning", "Noon", "Evening" } do
  rows[i] = { title = name, tap = { label = name, args = "note " .. i, form = fields }, menu = { { label = "Coast", args = "coast " .. i, form = which } } }
end
page.show { title = "Tides", cards = { { kind = "list", items = rows }, { kind = "text", text = saved } },
  buttons = { { label = "Add", args = "add", form = fields }, { label = "Coast", args = "coast", form = which } } }
"#;

/// What is typed next goes into the first field, and never to a button that closes or sends the form.
#[test]
fn a_form_begins_with_its_first_field() {
    // “Add” is the first thing to press on its page, as “Cancel” is in the form.
    let mut w = Window::open(&ASKS.replace("{ kind = \"list\", items = rows }, ", ""));
    w.click("Add");
    assert_eq!(w.at(), "field Metres", "from the first button");
    let mut w = Window::open(ASKS);
    w.click("Add");
    assert_eq!(w.at(), "field Metres", "from a button after a list");
    w.click("Cancel");
    for row in ["Morning", "Evening"] {
        w.focus_row(row);
        w.enter();
        assert_eq!(w.at(), "field Metres", "from the row {row}");
        w.click("Cancel");
    }
    // Only a choice: a list, in a page that comes after a list.
    w.click("Coast");
    assert_eq!(w.at(), "row North");
    w.click("Cancel");
    for row in ["Morning", "Noon", "Evening"] {
        let Stop::Row(c, r) = w.row(row) else { unreachable!() };
        w.state.focus = Some(Stop::RowButton(c, r, 0));
        w.enter();
        assert_eq!(w.at(), "row North", "from the row {row}, and not what is in the same place");
        w.click("Cancel");
    }

    // All of it with the keyboard.
    w.click("Add");
    w.state.typed(w.state.focus.unwrap(), "1.2");
    w.enter();
    assert!(w.state.page.cards.iter().any(|c| matches!(&c.body, Body::Text(l) if l[0].text().contains(r#""metres":"1.2""#))));
}

/// Enter again and again on the same button. There may be more on the page after the first time, and the values of the button may change.
#[test]
fn the_same_button_again() {
    let source = r#"-- @title Tides
-- @page all
local n = tonumber(store.get("n") or "0")
if args[1] == "add" then n = n + 1 elseif args[1] == "set" then n = tonumber(args[2]) end
store.set("n", tostring(n))
local cards = { { kind = "stat", value = n } }
if n > 0 then cards[2] = { kind = "list", items = { { title = "Undo " .. n, tap = { args = "set " .. n - 1 } } } } end
page.show { title = "Tides", cards = cards, previous = n > 0 and { label = "Day " .. n - 1, args = "set " .. n - 1 } or nil,
  next = { label = "Day " .. n + 1, args = "set " .. n + 1 },
  buttons = { { label = "Add one", args = "add" }, { label = "One more", args = "set " .. n + 1 } } }
"#;
    let mut w = Window::open(source);
    for (label, before, after) in [("Add one", 0, 3), ("One more", 3, 6), ("Day 7 ›", 6, 9)] {
        assert_eq!(w.stat(), before.to_string());
        w.click(label);
        w.enter();
        w.enter();
        assert_eq!(w.stat(), after.to_string(), "three times “{label}”, now at {}", w.at());
    }
    w.click("‹ Day 8");
    w.enter();
    assert_eq!((w.stat().as_str(), w.at().as_str()), ("7", "button ‹ Day 6"));
}

/// The plugin has drawn its page again, and the click was meant for the one before. It does the same thing then, or nothing.
#[test]
fn a_click_that_comes_late() {
    // By their place, as many plugins do. So “rm 2” is another row afterwards.
    let source = r#"-- @title Tides
-- @page all
local all = json.decode(store.get("all") or '["Ebb","Flood","Neap","Spring","Spring"]')
if args[1] == "rm" then table.remove(all, tonumber(args[2])) end
if args[1] == "clear" then all = {} end
local sure = { title = "All of them?" }
store.set("all", json.encode(all))
local rows = {}
for i, name in ipairs(all) do
  rows[i] = { title = name, tap = { args = "rm " .. i }, menu = { { label = "Delete", args = "rm " .. i, danger = true } } }
end
page.show { title = "Tides", cards = { { kind = "list", items = rows } },
  previous = { label = "Before", args = "clear", form = #all == 5 and sure or nil },
  buttons = { { label = "Delete the first: " .. #all, args = "rm 1" }, { label = "Delete", args = "rm " .. #all, danger = true },
    { label = "Clear", args = "clear", danger = true, form = #all == 5 and sure or nil },
    { label = "Begin again", args = "clear", form = #all == 5 and sure or nil },
    { label = "Empty", args = "clear", danger = true, form = #all < 5 and sure or nil },
    { label = "None", args = "clear", form = #all < 5 and sure or nil } } }
"#;
    let mut w = Window::open(source);
    let row = |w: &mut Window, title: &str, button: bool| {
        let Stop::Row(c, r) = w.row(title) else { unreachable!() };
        let stop = if button { Stop::RowButton(c, r, 0) } else { Stop::Row(c, r) };
        let Did::Send(event) = w.state.activate(stop) else { panic!("{title}") };
        event
    };
    let late = [row(&mut w, "Flood", false), row(&mut w, "Flood", true), row(&mut w, "Neap", true)];
    let first = row(&mut w, "Ebb", true);
    // Three of these ask first now and don't afterwards, and two the other way round.
    let buttons = w.state.page.buttons.clone();
    w.send(first);
    assert_eq!(w.titles(), ["Flood", "Neap", "Spring", "Spring"]);
    let same = buttons.iter().filter(|b| w.state.page.buttons.iter().any(|now| now.id == b.id)).count();
    assert_eq!((buttons.len(), same), (7, 0), "one that asks is never one that doesn't");
    let buttons = buttons.into_iter().map(|b| PageEvent::Button(b.id));
    for event in late.into_iter().chain(buttons) {
        w.l.engine.page_event(&w.state.page, event);
    }
    // What the page has now still works, and shows what the others did.
    let ebb = row(&mut w, "Flood", true);
    w.send(ebb);
    assert_eq!(w.titles(), ["Neap", "Spring", "Spring"], "nothing that nobody wanted to delete");
    // Two that are the same in everything but their place aren't the same: the second one goes, and the first stays.
    assert_ne!(row(&mut w, "Neap", true), row(&mut w, "Spring", true));
}

/// Only a number in the title changes in both rows. The time that is left is the same row, as its button does the same. Another order isn't.
#[test]
fn the_time_goes_on_and_the_next_order_comes() {
    let source = r#"-- @title Tides
-- @page all
local n = tonumber(store.get("n") or "0") + 1
store.set("n", tostring(n))
local rows = {
  { title = "Ebb in " .. 90 - n .. " s", menu = { { label = "Stop", args = "stop ebb" } } },
  { title = "Order " .. 100 + n, menu = { { label = "Cancel", args = "cancel " .. 100 + n, danger = true } } },
  { title = "Flood in " .. 50 - n .. " s", tap = { args = "flood" }, menu = { { label = "Stop", args = "stop flood" } } },
  { title = "Boat " .. n, tap = { args = "boat " .. n } },
}
page.show { title = "Tides", cards = { { kind = "list", items = rows } }, refresh = { args = "" } }
"#;
    for (r, button, before, after) in [
        (0, true, "Stop of Ebb in 89 s", "Stop of Ebb in 88 s"),
        (1, true, "Cancel of Order 101", "row Order 102"),
        (2, true, "Stop of Flood in 49 s", "Stop of Flood in 48 s"),
        (2, false, "row Flood in 49 s", "row Flood in 48 s"),
        (3, false, "row Boat 1", "row Boat 2"),
    ] {
        let mut w = Window::open(source);
        w.state.focus = Some(if button { Stop::RowButton(0, r, 0) } else { Stop::Row(0, r) });
        assert_eq!(w.at(), before);
        let again = w.state.page.buttons.iter().find(|b| b.label == "Refresh").unwrap().id.clone();
        w.show(PageEvent::Button(again), false);
        assert_eq!(w.at(), after);
        // Nothing is pressed on what the user hasn't seen yet.
        let other = matches!(r, 1 | 3);
        assert_eq!(w.key("enter").is_none(), other, "{after}");
    }
}

/// A page that is only drawn again, perhaps with a new card above, takes nothing away from the user.
#[test]
fn drawn_again() {
    let source = r#"-- @title Tides
-- @page all
local n = tonumber(store.get("n") or "0") + 1
store.set("n", tostring(n))
local rows, few = {}, {}
for i = 1, 20 do rows[i] = { title = "Tide " .. i, trailing = "seen " .. n .. " times", tap = { args = "x " .. i } } end
for i = 1, 3 do few[i] = { title = "Coast " .. i } end
local cards = { { kind = "list", items = rows }, { kind = "list", items = few } }
if n > 1 then table.insert(cards, 1, { kind = "text", text = "The water rises" }) end
page.show { title = "Tides", cards = cards, refresh = { args = "" } }
"#;
    let mut w = Window::open(source);
    let refresh = |w: &mut Window| {
        let id = w.state.page.buttons.iter().find(|b| b.label == "Refresh").unwrap().id.clone();
        w.send(PageEvent::Button(id));
    };
    // The search of the long list.
    let search = w.state.focus.unwrap();
    assert_eq!(search, Stop::Search(0));
    w.state.typed(search, "tide 1");
    refresh(&mut w);
    assert_eq!((w.state.focus, w.state.text(Stop::Search(1)).as_str()), (Some(Stop::Search(1)), "tide 1"));
    w.focus_row("Tide 12");
    refresh(&mut w);
    assert_eq!(w.at(), "row Tide 12");

    // A form with a mistake is the same form again.
    let mut w = Window::open(ASKS);
    w.click("Add");
    let Some(Stop::Field(c, _)) = w.state.focus else { panic!("{}", w.at()) };
    w.state.focus = Some(Stop::Field(c, 1));
    w.state.typed(Stop::Field(c, 1), "Den Helder");
    w.enter(); // Without the first field, which it needs.
    assert_eq!(w.at(), "field Where");
    assert_eq!(w.state.text(w.state.focus.unwrap()), "Den Helder");
}
