//! What a page looks like for the user right now: the plugin's page with what was typed and chosen on it, where the focus is, and what a key
//! does. No drawing here.
use super::sight::Side;
use super::{fit, same};
use jiff::{ToSpan, civil::Date};
use launcher_core::Tone;
use launcher_core::page::{Body, Button as PageButton, Card, ChartKind, Field as FormField, Input, Page, PageEvent, Row as ListRow};
use launcher_core::secrets::Secret;
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

/// Set by the launcher for its own question whether a plugin may do something. Nobody should say yes to that by typing on.
pub const PERMISSIONS: &str = "Permissions";
const GUARD: Duration = Duration::from_millis(500);
/// So many ticks without anything make a pause of half a second. One more than that has, because the first may have begun before the pause.
pub const TICK: Duration = Duration::from_millis(50);
const TICKS: u8 = 11;
/// "Not now" on the launcher's question.
const LATER: &str = "later";
/// What goes away so soon after it was pressed went because of that.
const OWN: Duration = Duration::from_secs(2);
/// Longer lists and tables scroll by themselves inside the page.
pub const LONG: usize = 50;

/// Something the keyboard can stop at. The first number is the card, the second the row, field or column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stop {
    Search(usize),
    Row(usize, usize),
    RowButton(usize, usize, usize),
    Head(usize, usize),
    /// A row of a long table, only to be able to scroll it.
    Line(usize, usize),
    Chart(usize),
    Gallery(usize),
    Field(usize, usize),
    Submit(usize),
    /// A button in the middle of the page.
    CardButton(usize, usize),
    /// A button of the page itself.
    Button(usize),
}
use Stop::*;

/// Where on the page something is for the user, at the moment of a key.
pub type Sides<'a> = &'a dyn Fn(Stop) -> Side;

/// Where a stop is. Tab goes from group to group, the arrows from line to line and within a line.
struct Place {
    stop: Stop,
    column: u8,
    group: usize,
    line: usize,
}

/// What the window has to do after a key or click.
#[derive(Debug, PartialEq)]
pub enum Did {
    /// Not ours: text for the field with the focus, or a key nobody wants.
    Pass,
    Nothing,
    Send(PageEvent),
    Close,
    /// Scroll the page by so many of its heights.
    Scroll(f32),
    /// Let the user look for a file or folder for this field.
    Pick(usize, usize),
}

/// What a page is that takes the place of the one before it.
#[derive(Debug, PartialEq)]
pub enum Came {
    /// The same one with news. The user is reading it, so it stays where it is.
    Same,
    /// The next one, from its beginning.
    Next,
    /// One that the user has been on before, scrolled as far as this.
    Back(f32),
}

/// What had the focus, and what is needed to find it again on the next version of the page.
pub struct Had {
    stop: Stop,
    names: Vec<String>,
    /// Its place on the page.
    at: usize,
    /// The row that it is or belongs to, or that Enter in a search presses.
    row: Option<Was>,
    /// What is on the button of a row.
    label: String,
}
/// A row, and the ids of all the others in its list.
struct Was {
    r: usize,
    id: String,
    /// What it does and says, if it has no name of its own: `same::no_name`.
    says: Option<(String, String)>,
    ids: Vec<String>,
}

/// What the user pressed on a page that is gone, to give it the focus when that page comes back.
struct Left {
    had: Had,
    /// What the rows of its list said.
    rows: Vec<u64>,
    scrolled: f32,
    when: Instant,
}
/// So many pages lead back.
const LEFT: usize = 8;

/// A text field by what it's called, so that it survives a new version of the page. None: the search of the card.
pub type Name = (String, Option<String>);

pub struct State {
    pub page: Page,
    pub focus: Option<Stop>,
    /// Nobody has chosen what gets the focus. `choose` does it as soon as it is known what can be seen.
    pub fresh: bool,
    places: Vec<Place>,
    /// For each card the rows to show, after searching and sorting.
    pub shown: Vec<Vec<usize>>,
    search: HashMap<String, String>,
    /// Column, and whether the largest comes first.
    pub sort: HashMap<String, (usize, bool)>,
    /// What the plugin sent for each field. Another value than last time replaces the user's.
    sent: HashMap<(String, String), Value>,
    /// What was typed into fields for passwords and keys, by card and field. It is in no version of the page, and leaves with `Submit`.
    secrets: HashMap<(String, String), Secret>,
    /// For each gallery how many pictures are side by side.
    pub across: HashMap<String, usize>,
    /// On the launcher's question: ticks since anything happened, and whether there was a pause since it came. Not times, because a clock goes on while
    /// the window stands still, and nobody sees anything new then.
    ticks: u8,
    read: bool,
    /// When news has taken away what the user was about to press.
    taken: Option<Instant>,
    /// The button that destroys something and that Enter has only led to, and when it was pressed there last.
    led: Option<(Stop, Instant)>,
    /// What was pressed last, and what was pressed on the pages before this one, the newest last.
    pressed: Option<Left>,
    left: Vec<Left>,
    /// The user has gone to another tab, and the page for it is on its way.
    tab_chosen: bool,
}

/// As it is written, so that 0.1 doesn't become 0.10000000149.
fn exact(v: f32) -> f64 {
    v.to_string().parse().unwrap_or_default()
}

fn selected(body: &mut Body) -> Option<&mut Option<usize>> {
    match body {
        Body::Chart { selected, .. } | Body::Gallery { selected, .. } => Some(selected),
        _ => None,
    }
}

pub fn value(input: &Input) -> Value {
    match input {
        Input::Text { value, .. } | Input::Choice { value, .. } | Input::Date(value) => value.as_str().into(),
        Input::Switch(on) => (*on).into(),
        Input::Slider { value, .. } => exact(*value).into(),
        Input::Folder(path) | Input::File(path) => match (path.trim().strip_prefix("~/"), std::env::var("HOME")) {
            (Some(rest), Ok(home)) => format!("{home}/{rest}").into(),
            _ => path.trim().into(),
        },
        Input::Secret { .. } => Value::Null, // Only `Submit` has it.
    }
}

/// Put a value into a field. False when it doesn't fit.
fn put(input: &mut Input, new: &Value) -> bool {
    match (input, new) {
        (Input::Choice { value, options }, Value::String(new)) if options.contains(new) => *value = new.clone(),
        (Input::Text { value, .. } | Input::Date(value) | Input::Folder(value) | Input::File(value), Value::String(new)) => {
            *value = new.clone()
        }
        (Input::Switch(on), Value::Bool(new)) => *on = *new,
        (Input::Slider { value, min, max, .. }, Value::Number(new)) => {
            *value = (new.as_f64().unwrap_or_default() as f32).min(*max).max(*min)
        }
        _ => return false,
    }
    true
}

impl State {
    pub fn new(page: Page) -> State {
        let mut state = State {
            page: Page::default(),
            focus: None,
            fresh: false,
            places: vec![],
            shown: vec![],
            search: HashMap::new(),
            sort: HashMap::new(),
            sent: HashMap::new(),
            secrets: HashMap::new(),
            across: HashMap::new(),
            ticks: 0,
            read: false,
            taken: None,
            led: None,
            pressed: None,
            left: vec![],
            tab_chosen: false,
        };
        state.replace(page, false);
        state.reopened();
        state
    }

    /// The window shows this page from now on.
    pub fn reopened(&mut self) {
        (self.ticks, self.read) = (0, false);
        self.focus = self.focus.filter(|_| self.page.by != PERMISSIONS);
        self.fresh = self.focus.is_none();
    }

    /// The launcher's question came up only just now: a key or click was meant for what was there before.
    pub fn guarded(&self) -> bool {
        self.page.by == PERMISSIONS && !self.read
    }

    /// A key, a click or something that moves. On the launcher's question this has not been read yet, so the pause begins again. True if there was one
    /// before it.
    pub fn stir(&mut self) -> bool {
        let still = self.rested();
        self.ticks = 0;
        still
    }
    /// Nothing has happened for so long that a button of the launcher's question can agree to something.
    pub fn rested(&self) -> bool {
        self.page.by != PERMISSIONS || self.ticks >= TICKS
    }
    /// The question is on the screen, and nothing has happened for one more tick.
    pub fn tick(&mut self) {
        self.ticks = (self.ticks + 1).min(TICKS);
        self.read |= self.ticks == TICKS;
    }
    /// Whether a key or click on this counts. `still`: whether there was a pause before it. A no always counts, and a switch as soon as the question can
    /// have been seen. All others agree to something.
    pub fn counts(&self, stop: Stop, still: bool) -> bool {
        match stop {
            _ if self.page.by != PERMISSIONS => true,
            Button(b) if self.page.buttons.get(b).is_some_and(|b| b.id == LATER) => true,
            Submit(_) | Button(_) | CardButton(..) | RowButton(..) | Row(..) => still,
            _ => !self.guarded(),
        }
    }

    /// A plugin has only just taken away what had the focus. Whoever presses a key now that does something meant what was there before. Moving on is
    /// no danger, and in a field a letter is a letter.
    fn too_soon(&self, key: &str) -> bool {
        let types = key != "enter" && self.focus.is_some_and(|s| self.typing(s).is_some());
        let moves = matches!(key, "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown");
        !types && !moves && self.taken.is_some_and(|t| t.elapsed() < GUARD)
    }

    /// Enter goes to this instead of pressing it. If it destroys something, the next one waits: whoever presses Enter twice hasn't read what the second
    /// one would do.
    fn lead(&mut self, to: Stop) -> Did {
        self.focus = Some(to);
        self.led = self.destroys(to).then(|| (to, Instant::now()));
        Did::Nothing
    }
    /// Whether this key comes too soon for the button that Enter has led to. Then its time begins again.
    fn only_led(&mut self, key: &str) -> bool {
        let there = |&(stop, at): &(Stop, Instant)| self.focus == Some(stop) && at.elapsed() < GUARD;
        let soon = matches!(key, "enter" | "space") && self.led.as_ref().is_some_and(there);
        if soon {
            self.led = self.led.map(|(stop, _)| (stop, Instant::now()));
        }
        soon
    }
    fn destroys(&self, stop: Stop) -> bool {
        let one = match stop {
            Button(b) => self.page.buttons.get(b),
            CardButton(c, b) => self.card_buttons(c).get(b),
            RowButton(c, r, b) => match self.page.cards.get(c).map(|c| &c.body) {
                Some(Body::List { rows, .. }) => rows.get(r).and_then(|r| r.buttons.get(b)),
                _ => None,
            },
            _ => None,
        };
        one.is_some_and(|b| b.tone == Tone::Error)
    }

    /// Every key is for the page. Only somebody who has clicked on a field for typing types there.
    pub fn takes_all(&self) -> bool {
        self.page.all_keys && self.page.by != PERMISSIONS && self.focus.is_none_or(|s| self.typing(s).is_none())
    }

    /// A letter is typed: into the field with the focus, or because the page gets every key.
    pub fn types(&self) -> bool {
        self.takes_all() || self.focus.is_some_and(|s| self.typing(s).is_some())
    }

    /// The page has been laid out. Without a focus, the first thing that is in sight gets it, but nothing that destroys something, and nothing
    /// on the launcher's own question. True if that has changed something.
    pub fn choose(&mut self, side: Sides) -> bool {
        if !std::mem::take(&mut self.fresh) {
            return false;
        }
        let before = self.focus;
        let here = |s: &Stop| side(*s) == Side::Here;
        let good = |s: &Stop| match *s {
            Head(..) => false,
            Button(b) => self.page.buttons[b].tone == Tone::Accent,
            CardButton(c, b) => self.card_buttons(c).get(b).is_some_and(|b| b.tone != Tone::Error),
            _ => true,
        };
        let any = !self.page.all_keys && self.page.by != PERMISSIONS;
        let first = || self.places.iter().map(|p| p.stop).filter(good).find(here).filter(|_| any);
        self.focus = self.focus.filter(here).or_else(first);
        self.focus != before
    }

    fn card_buttons(&self, c: usize) -> &[PageButton] {
        match self.page.cards.get(c).map(|c| &c.body) {
            Some(Body::Buttons(all)) => all,
            _ => &[],
        }
    }

    /// The button that leads back, if there is one on this page. Nothing but Escape itself leads away from the launcher's own question.
    pub fn back(&self) -> Option<String> {
        let id = self.page.back.as_ref().filter(|_| self.page.by != PERMISSIONS)?;
        let inside = (0..self.page.cards.len()).flat_map(|c| self.card_buttons(c));
        self.page.buttons.iter().chain(inside).any(|b| b.id == *id).then(|| id.clone())
    }

    // ---------- changes from the plugin ----------

    /// A new version of the page. What the user typed, chose and focused stays. `answer`: to what the user did last, and nothing was done since.
    pub fn replace(&mut self, mut page: Page, answer: bool) -> Came {
        // The launcher's question is short, and nothing of it may be missing.
        if page.by != PERMISSIONS {
            fit::page(&mut page);
        }
        page.cards.iter_mut().for_each(|c| self.keep(c));
        page.tab = page.tab.min(page.tabs.len().saturating_sub(1));
        let (before, own) = (self.had(), answer && self.own());
        let ours = page.by == PERMISSIONS;
        let tab = answer && std::mem::take(&mut self.tab_chosen);
        // A question that says something else is a new one, and Enter must not find an old focus on "Allow".
        let turned = if ours {
            same::asks_else(&self.page, &page)
        } else {
            answer && (tab || same::turned(&self.page, &page, self.list(), self.goes_on(&page)))
        };
        self.page = page;
        if !turned {
            let led = self.led.filter(|led| self.focus == Some(led.0));
            self.settle(before, own);
            self.led = led.and_then(|(_, at)| Some((self.focus?, at))); // The same button may have another place now.
            return Came::Same;
        }
        self.lay_out();
        let same = before.as_ref().and_then(|had| self.find_stop(had));
        let back = || (0..self.left.len()).rev().find_map(|i| Some((i, self.stop_again(&self.left[i])?)));
        if ours {
            (self.focus, self.fresh, self.ticks, self.read) = (None, false, 0, false);
        } else if let Some((i, stop)) = (same.is_none() && !tab).then(back).flatten() {
            let scrolled = self.left[i].scrolled;
            self.left.truncate(i);
            (self.focus, self.fresh) = (Some(stop), false);
            return Came::Back(scrolled);
        } else {
            if same.is_none() && !tab {
                self.left.extend(self.pressed.take());
                self.left.drain(..self.left.len().saturating_sub(LEFT));
            }
            (self.focus, self.fresh) = (same, true);
        }
        Came::Next
    }

    /// The user has pressed something, and another page may come of it. `scrolled`: how far this one is.
    pub fn leaving(&mut self, scrolled: f32) {
        self.pressed = self.had().map(|had| {
            let list = match had.stop {
                Row(c, _) | RowButton(c, ..) => self.page.cards.get(c).map(|c| &c.body),
                _ => None,
            };
            let rows = if let Some(Body::List { rows, .. }) = list { rows.iter().map(same::said).collect() } else { vec![] };
            Left { had, rows, scrolled, when: Instant::now() }
        });
    }

    /// What has the focus is what the user has just pressed. If the answer to that takes it away, they know why.
    fn own(&self) -> bool {
        let Some((stop, names, _)) = self.whereabouts() else { return false };
        let same = |l: &Left| std::mem::discriminant(&l.had.stop) == std::mem::discriminant(&stop) && l.had.names == names;
        self.pressed.as_ref().is_some_and(|l| same(l) && l.when.elapsed() < OWN)
    }
    /// The card with the list in which the user has pressed something last.
    fn list(&self) -> Option<&str> {
        let had = &self.pressed.as_ref()?.had;
        had.names.first().filter(|_| matches!(had.stop, Row(..) | RowButton(..))).map(String::as_str)
    }

    /// The button that the user has pressed isn't on the new page, or it says something else there.
    fn goes_on(&self, page: &Page) -> bool {
        fn label<'a>(page: &'a Page, had: &Had) -> Option<&'a str> {
            let mut cards = page.cards.iter().filter(|c| Some(&c.id) == had.names.first());
            let all = match (had.stop, cards.next().map(|c| &c.body)) {
                (Button(_), _) => &page.buttons,
                (CardButton(..), Some(Body::Buttons(all))) => all,
                _ => return None,
            };
            all.iter().find(|b| Some(&b.id) == had.names.last()).map(|b| b.label.as_str())
        }
        self.pressed.as_ref().is_some_and(|l| label(&self.page, &l.had) != label(page, &l.had))
    }

    /// What was pressed, on this page. A row that says something else now is the one that wasn't there before, or it stands in the same place.
    fn stop_again(&self, left: &Left) -> Option<Stop> {
        if let Some(stop) = self.find_stop(&left.had) {
            return Some(stop);
        }
        let (Row(..) | RowButton(..)) = left.had.stop else { return None };
        let c = self.page.cards.iter().position(|c| Some(&c.id) == left.had.names.first())?;
        let Body::List { rows, .. } = &self.page.cards[c].body else { return None };
        let new: Vec<usize> = self.shown[c].iter().copied().filter(|r| !left.rows.contains(&same::said(&rows[*r]))).collect();
        // Another list that only has the same place on its page.
        if (self.shown[c].len() - new.len()) * 2 < left.rows.len().saturating_sub(1) {
            return None;
        }
        match new[..] {
            [r] => Some(Row(c, r)),
            _ => self.near(&left.had),
        }
    }

    /// A new version of one card. `answer`: the user has done nothing since they pressed something.
    pub fn card(&mut self, mut card: Card, answer: bool) {
        let (before, own) = (self.had(), answer && self.own());
        if let Some(at) = self.page.cards.iter().position(|c| c.id == card.id) {
            let others = self.page.cards.iter().enumerate().filter(|(i, _)| *i != at).map(|(_, c)| c);
            if self.page.by != PERMISSIONS {
                fit::card(&mut card, others);
            }
            self.keep(&mut card);
            self.page.cards[at] = card;
            self.settle(before, own);
        }
    }

    /// Put the user's values into a card that has just come.
    fn keep(&mut self, card: &mut Card) {
        let old = self.page.cards.iter().find(|c| c.id == card.id).map(|c| &c.body);
        if let Some(selected) = selected(&mut card.body) {
            let (name, new) = ((card.id.clone(), String::new()), serde_json::json!(*selected));
            let same = self.sent.get(&name) == Some(&new);
            self.sent.insert(name, new);
            if let Some(Body::Chart { selected: mine, .. } | Body::Gallery { selected: mine, .. }) = old.filter(|_| same) {
                *selected = *mine;
            }
        }
        let Body::Form { fields, .. } = &mut card.body else { return };
        for field in fields {
            let name = (card.id.clone(), field.id.clone());
            let new = value(&field.input);
            let same = self.sent.get(&name) == Some(&new);
            self.sent.insert(name, new);
            if let Some(Body::Form { fields, .. }) = old
                && let Some(mine) = fields.iter().find(|f| f.id == field.id).filter(|_| same)
            {
                put(&mut field.input, &value(&mine.input));
            }
        }
    }

    /// What has the focus: the names of it, and its place in the page.
    pub fn whereabouts(&self) -> Option<(Stop, Vec<String>, usize)> {
        let stop = self.focus?;
        Some((stop, self.names(stop), self.places.iter().position(|p| p.stop == stop)?))
    }

    fn names(&self, stop: Stop) -> Vec<String> {
        let card = |c: usize| self.page.cards.get(c).map(|c| c.id.clone()).unwrap_or_default();
        let row = |c: usize, r: usize| match self.page.cards.get(c).map(|c| &c.body) {
            Some(Body::List { rows, .. }) => rows.get(r),
            _ => None,
        };
        match stop {
            Search(c) | Chart(c) | Gallery(c) | Submit(c) => vec![card(c)],
            Row(c, r) => vec![card(c), row(c, r).map(|r| r.id.clone()).unwrap_or_default()],
            RowButton(c, r, b) => {
                let row = row(c, r);
                let button = row.and_then(|r| r.buttons.get(b)).map(|b| b.id.clone());
                vec![card(c), row.map(|r| r.id.clone()).unwrap_or_default(), button.unwrap_or_default()]
            }
            Head(c, n) | Line(c, n) => vec![card(c), n.to_string()],
            Field(c, f) => vec![card(c), self.field(c, f).map(|f| f.id.clone()).unwrap_or_default()],
            CardButton(c, b) => vec![card(c), self.card_buttons(c).get(b).map(|b| b.id.clone()).unwrap_or_default()],
            Button(b) => vec![self.page.buttons.get(b).map(|b| b.id.clone()).unwrap_or_default()],
        }
    }

    fn had(&self) -> Option<Had> {
        self.had_at(self.focus?)
    }
    /// Everything about something on the page, to find it again after a change.
    pub fn had_at(&self, stop: Stop) -> Option<Had> {
        let (names, at) = (self.names(stop), self.places.iter().position(|p| p.stop == stop)?);
        let (row, label) = match stop {
            Row(c, r) => (self.was(c, r), None),
            RowButton(c, r, b) => (self.was(c, r), self.list_rows(c).get(r).and_then(|r| r.buttons.get(b))),
            Search(c) => (self.first(c).and_then(|r| self.was(c, r)), None),
            _ => (None, None),
        };
        Some(Had { stop, names, at, row, label: label.map(|b| b.label.clone()).unwrap_or_default() })
    }
    fn was(&self, c: usize, r: usize) -> Option<Was> {
        let (rows, row) = (self.list_rows(c), self.list_rows(c).get(r)?);
        Some(Was {
            r,
            id: row.id.clone(),
            says: same::no_name(row).map(|(does, says)| (does.into(), says)),
            ids: rows.iter().map(|r| r.id.clone()).collect(),
        })
    }
    /// Is this the same row? By its id, but without one from the plugin that is what the row says, such as "Tea 5 s". Then all rows are still there, and
    /// this one, which wasn't there before, says the same but for its numbers. "Order 101" and "Order 102" with ids of their own are two things.
    fn is(&self, c: usize, r: usize, was: &Was) -> bool {
        let rows = self.list_rows(c);
        let says =
            |row: &ListRow| was.says.as_ref().zip(same::no_name(row)).is_some_and(|(was, now)| (was.0.as_str(), &was.1) == (now.0, &now.1));
        let ticked = |row: &ListRow| rows.len() == was.ids.len() && !was.ids.contains(&row.id) && says(row);
        rows.get(r).is_some_and(|row| row.id == was.id || ticked(row))
    }
    fn list_rows(&self, c: usize) -> &[ListRow] {
        match self.page.cards.get(c).map(|c| &c.body) {
            Some(Body::List { rows, .. }) => rows,
            _ => &[],
        }
    }
    /// The row that Enter in the search of this card presses.
    fn first(&self, c: usize) -> Option<usize> {
        self.shown.get(c)?.first().copied()
    }

    /// Work out again what is where, after any change. The focus stays on the same thing, or on the row whose button is gone, wherever that row
    /// stands now. If that is gone too, it goes to what is in its place now, if the user has done that (`own`). After news nobody has chosen what is
    /// there, so the focus goes to the row there, but never to a button.
    fn settle(&mut self, before: Option<Had>, own: bool) {
        self.lay_out();
        let Some(had) = before else { return };
        let same = self.again(&had);
        let row = || self.row_again(&had).filter(|_| matches!(had.stop, RowButton(..))).map(|(c, r)| Row(c, r));
        self.focus = same.or_else(row).or_else(|| self.near(&had));
        if own {
            // Nor does the user's own press lead to something that destroys, unless it is the same button of the next row.
            self.focus =
                self.focus.filter(|s| same.is_some() || !matches!(*s, CardButton(c, b) if self.card_buttons(c)[b].tone == Tone::Error));
            self.fresh |= self.focus.is_none();
            return;
        }
        if same.is_none() {
            self.focus = match self.focus {
                Some(Row(c, r) | RowButton(c, r, _)) => Some(Row(c, r)),
                line => line.filter(|s| matches!(s, Line(..))),
            };
        }
        let other = match (same, &had.row) {
            (Some(Search(c)), Some(was)) => !self.first(c).is_some_and(|r| self.is(c, r, was)),
            (Some(Search(c)), None) => self.first(c).is_some(),
            (same, _) => same.is_none(),
        };
        if other {
            self.taken = Some(Instant::now());
        }
    }
    fn lay_out(&mut self) {
        self.shown = self.page.cards.iter().map(|c| self.rows(c)).collect();
        self.place();
        if !self.secrets.is_empty() {
            let there: Vec<_> = self.places.iter().filter_map(|p| self.secret(p.stop)).collect();
            self.secrets.retain(|name, _| there.contains(name));
        }
    }
    /// The same thing on the page as it is now.
    pub fn again(&self, had: &Had) -> Option<Stop> {
        self.find_stop(had).or_else(|| self.ticked(had))
    }
    /// The same thing by its names.
    fn find_stop(&self, had: &Had) -> Option<Stop> {
        if let Row(..) | RowButton(..) = had.stop {
            return self.find_row(had);
        }
        let alike = |p: &&Place| std::mem::discriminant(&p.stop) == std::mem::discriminant(&had.stop);
        let all = || self.places.iter().filter(alike).map(|p| p.stop);
        // A button is known by its id wherever it stands.
        let button = || all().find(|s| matches!(s, CardButton(..)) && self.names(*s).last() == had.names.last());
        all().find(|s| self.names(*s) == had.names).or_else(button)
    }
    /// Without an id of its own a row is called what it says, and several may say the same. Then it is the one in the same place, as long as there are as
    /// many rows as before, and else the same one of them from the top, or the last.
    fn row_again(&self, had: &Had) -> Option<(usize, usize)> {
        let was = had.row.as_ref()?;
        let c = self.page.cards.iter().position(|c| Some(&c.id) == had.names.first())?;
        let rows = self.list_rows(c);
        // A card of another kind, such as a table, shows rows as well, but none of these.
        let called = |r: &usize| rows.get(*r).is_some_and(|row| row.id == was.id);
        let all: Vec<usize> = self.shown[c].iter().copied().filter(called).collect();
        let nth = was.ids.iter().take(was.r).filter(|id| **id == was.id).count();
        let same = rows.len() == was.ids.len() && all.contains(&was.r);
        Some((c, if same { was.r } else { *all.get(nth).or(all.last())? }))
    }
    /// That row, or its button if it still has it.
    fn find_row(&self, had: &Had) -> Option<Stop> {
        let (c, r) = self.row_again(had)?;
        let RowButton(_, _, b) = had.stop else { return Some(Row(c, r)) };
        let all = &self.list_rows(c)[r].buttons;
        let button = |b: &usize| all.get(*b).map(|b| &b.id) == had.names.last();
        Some(b).filter(button).or_else(|| (0..all.len()).find(button)).map(|b| RowButton(c, r, b))
    }
    /// The row in the same place, if it is the same one though its id has changed.
    fn ticked(&self, had: &Had) -> Option<Stop> {
        let (Row(..) | RowButton(..), Some(was)) = (had.stop, &had.row) else { return None };
        let c = self.page.cards.iter().position(|c| Some(&c.id) == had.names.first())?;
        let r = Some(was.r).filter(|r| self.shown[c].contains(r) && self.is(c, *r, was))?;
        if let RowButton(..) = had.stop { self.same_button(c, r, had) } else { Some(Row(c, r)) }
    }
    /// The button of a row that is called the same as the one before.
    fn same_button(&self, c: usize, r: usize, had: &Had) -> Option<Stop> {
        let all = &self.list_rows(c).get(r)?.buttons;
        let by_id = all.iter().position(|b| Some(&b.id) == had.names.last());
        by_id.or_else(|| all.iter().position(|b| b.label == had.label)).map(|b| RowButton(c, r, b))
    }
    /// What stands in this place now, if it is in the same card, or else the last one before it. From a button of a row it is the same button of another
    /// row, or that row itself.
    fn near(&self, had: &Had) -> Option<Stop> {
        let c = self.page.cards.iter().position(|c| !matches!(had.stop, Button(_)) && Some(&c.id) == had.names.first())?;
        let at = if let RowButton(_, _, b) = had.stop { had.at.saturating_sub(b + 1) } else { had.at };
        let here = |p: &Place| match p.stop {
            Search(i) | Chart(i) | Gallery(i) | Submit(i) => i == c,
            Row(i, _) | RowButton(i, ..) | Head(i, _) | Line(i, _) | Field(i, _) | CardButton(i, _) => i == c,
            Button(_) => false,
        };
        let near = self.places.iter().enumerate().filter(|(_, p)| here(p)).min_by_key(|(i, _)| i.abs_diff(at))?.1.stop;
        match (near, had.stop) {
            (Row(c, r) | RowButton(c, r, _), RowButton(..)) => self.same_button(c, r, had).or(Some(Row(c, r))),
            (RowButton(c, r, _), _) => Some(Row(c, r)),
            _ => Some(near),
        }
    }

    fn rows(&self, card: &Card) -> Vec<usize> {
        match &card.body {
            Body::List { rows, search, .. } => {
                let text = self.search.get(&card.id).filter(|_| *search).map(|s| s.to_lowercase()).unwrap_or_default();
                let words: Vec<_> = text.split_whitespace().collect();
                let has = |i: &usize| {
                    let r = &rows[*i];
                    let all = || format!("{} {} {}", r.title, r.subtitle, r.note).to_lowercase();
                    words.is_empty() || words.iter().all(|w| all().contains(w))
                };
                (0..rows.len()).filter(has).collect()
            }
            Body::Table { rows, .. } => {
                let Some((column, down)) = self.sort.get(&card.id) else { return (0..rows.len()).collect() };
                let cell = |r: &Vec<String>| sort_key(r.get(*column).map(String::as_str).unwrap_or_default());
                let mut keys: Vec<_> = rows.iter().map(cell).enumerate().collect();
                keys.sort_by(|a, b| if *down { compare(&b.1, &a.1) } else { compare(&a.1, &b.1) });
                keys.into_iter().map(|k| k.0).collect()
            }
            _ => vec![],
        }
    }

    fn place(&mut self) {
        let mut all: Vec<Place> = vec![];
        let mut group = 0;
        for side in 0..=1 {
            for (c, card) in self.page.cards.iter().enumerate().filter(|(_, c)| self.column(c) == side) {
                let mut add = |group: usize, line: usize, stop: Stop| all.push(Place { stop, column: side, group, line });
                group += 1;
                match &card.body {
                    Body::List { rows, search, .. } => {
                        if *search {
                            add(group, 0, Search(c));
                            group += 1;
                        }
                        for (line, r) in self.shown[c].iter().enumerate() {
                            add(group, line, Row(c, *r));
                            (0..rows[*r].buttons.len()).for_each(|b| add(group, line, RowButton(c, *r, b)));
                        }
                    }
                    Body::Table { head, rows, sort } => {
                        if *sort {
                            (0..head.len()).for_each(|n| add(group, 0, Head(c, n)));
                            group += 1;
                        }
                        if rows.len() > LONG {
                            (0..rows.len()).for_each(|n| add(group, n, Line(c, n)));
                        }
                    }
                    Body::Chart { series, .. } if series.iter().any(|s| !s.values.is_empty()) => add(group, 0, Chart(c)),
                    Body::Gallery { tiles, .. } if !tiles.is_empty() => add(group, 0, Gallery(c)),
                    Body::Form { fields, submit } => {
                        for f in 0..fields.len() {
                            add(group, 0, Field(c, f));
                            group += 1;
                        }
                        if !submit.is_empty() {
                            add(group, 0, Submit(c));
                        }
                    }
                    Body::Buttons(all) => (0..all.len()).for_each(|b| add(group, 0, CardButton(c, b))),
                    _ => {}
                }
            }
        }
        (0..self.page.buttons.len()).for_each(|b| all.push(Place { stop: Button(b), column: 2, group: group + 1, line: 0 }));
        self.places = all;
    }

    /// The column of a card, 0 or 1.
    pub fn column(&self, card: &Card) -> u8 {
        if self.page.columns == 2 { card.column.min(1) } else { 0 }
    }

    // ---------- what the user does ----------

    pub fn field(&self, c: usize, f: usize) -> Option<&FormField> {
        match &self.page.cards.get(c)?.body {
            Body::Form { fields, .. } => fields.get(f),
            _ => None,
        }
    }
    fn input(&mut self, c: usize, f: usize) -> Option<&mut Input> {
        match &mut self.page.cards.get_mut(c)?.body {
            Body::Form { fields, .. } => fields.get_mut(f).map(|f| &mut f.input),
            _ => None,
        }
    }

    /// A field for a password or a key: its card and its name.
    pub fn secret(&self, stop: Stop) -> Option<(String, String)> {
        let Field(c, f) = stop else { return None };
        let field = self.field(c, f).filter(|f| matches!(f.input, Input::Secret { .. }))?;
        Some((self.page.cards[c].id.clone(), field.id.clone()))
    }
    /// The window hides, and whoever opens it next shall not find half a password in it.
    pub fn forget_secrets(&mut self) {
        self.secrets.clear();
    }

    /// None when this isn't a field for typing, else whether it has several lines.
    pub fn typing(&self, stop: Stop) -> Option<bool> {
        match stop {
            Search(_) => Some(false),
            Field(c, f) => match self.field(c, f)?.input {
                Input::Text { lines, .. } => Some(lines > 1),
                Input::Folder(_) | Input::File(_) | Input::Secret { .. } => Some(false),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn name(&self, stop: Stop) -> Option<Name> {
        self.typing(stop)?;
        let mut names = self.names(stop).into_iter();
        Some((names.next()?, names.next()))
    }
    pub fn find(&self, name: &Name) -> Option<Stop> {
        self.places.iter().map(|p| p.stop).find(|s| self.name(*s).as_ref() == Some(name))
    }
    pub fn text(&self, stop: Stop) -> String {
        match stop {
            Search(c) => self.search.get(&self.page.cards[c].id).cloned().unwrap_or_default(),
            Field(c, f) => match self.field(c, f).map(|f| &f.input) {
                Some(Input::Text { value, .. } | Input::Folder(value) | Input::File(value)) => value.clone(),
                Some(Input::Secret { .. }) => match self.secret(stop).and_then(|name| self.secrets.get(&name)) {
                    Some(secret) => secret.reveal().into(),
                    None => String::new(),
                },
                _ => String::new(),
            },
            _ => String::new(),
        }
    }
    pub fn placeholder(&self, stop: Stop) -> String {
        match stop {
            Search(_) => "Search".into(),
            Field(c, f) => match self.field(c, f).map(|f| &f.input) {
                Some(Input::Text { hint, .. }) => hint.clone(),
                Some(Input::Folder(_)) => "~/Documents".into(),
                Some(Input::File(_)) => "~/Documents/file.txt".into(),
                Some(Input::Secret { set: true }) => "Saved. What you type here replaces it".into(),
                Some(Input::Secret { set: false }) => "Nothing saved yet".into(),
                _ => String::new(),
            },
            _ => String::new(),
        }
    }
    /// How many lines a text field asks for.
    pub fn lines(&self, stop: Stop) -> u8 {
        match stop {
            Field(c, f) => match self.field(c, f).map(|f| &f.input) {
                Some(Input::Text { lines, .. }) => *lines,
                _ => 1,
            },
            _ => 1,
        }
    }
    /// The card and row of a stop in a list or table, as they are shown.
    pub fn position(&self, stop: Stop) -> Option<(usize, usize)> {
        match stop {
            Row(c, r) | RowButton(c, r, _) => Some((c, self.shown.get(c)?.binary_search(&r).ok()?)), // In their own order.
            Line(c, n) => Some((c, n)),
            _ => None,
        }
    }
    /// All that the keyboard can stop at.
    pub fn stops(&self) -> impl Iterator<Item = Stop> + use<'_> {
        self.places.iter().map(|p| p.stop)
    }
    /// How many places Tab goes to.
    pub fn groups(&self) -> usize {
        let mut all: Vec<_> = self.places.iter().map(|p| p.group).collect();
        all.dedup();
        all.len()
    }
    /// Say something below a field.
    pub fn warn(&mut self, stop: Stop, text: &str) {
        if let Field(c, f) = stop
            && let Some(Body::Form { fields, .. }) = self.page.cards.get_mut(c).map(|c| &mut c.body)
            && let Some(field) = fields.get_mut(f)
        {
            field.warn = text.into();
        }
    }
    /// All fields for typing.
    pub fn texts(&self) -> Vec<Stop> {
        self.places.iter().map(|p| p.stop).filter(|s| self.typing(*s).is_some()).collect()
    }

    /// Text was typed. True when it changed a field, which the plugin wants to know. A secret stays here until it is sent.
    pub fn typed(&mut self, stop: Stop, text: &str) -> bool {
        if let Some(name) = self.secret(stop) {
            self.secrets.insert(name, Secret::new(text.into()));
            return false;
        }
        match stop {
            Search(c) => {
                let before = self.had();
                self.search.insert(self.page.cards[c].id.clone(), text.into());
                self.settle(before, true);
                false
            }
            Field(c, f) => match self.input(c, f) {
                Some(Input::Text { value, .. } | Input::Folder(value) | Input::File(value)) if value != text => {
                    *value = text.into();
                    true
                }
                _ => false,
            },
            _ => false,
        }
    }

    pub fn change(&self, c: usize, f: usize) -> Did {
        let Some(field) = self.field(c, f) else { return Did::Nothing };
        Did::Send(PageEvent::Change { card: self.page.cards[c].id.clone(), field: field.id.clone(), value: value(&field.input) })
    }
    pub fn set(&mut self, c: usize, f: usize, new: Value) -> Did {
        let Some(input) = self.input(c, f) else { return Did::Nothing };
        let old = value(input);
        if put(input, &new) && value(input) != old { self.change(c, f) } else { Did::Nothing }
    }

    pub fn tab(&mut self, to: usize) -> Did {
        if to >= self.page.tabs.len() || to == self.page.tab {
            return Did::Nothing;
        }
        (self.page.tab, self.tab_chosen) = (to, true);
        Did::Send(PageEvent::Tab(to))
    }

    /// The box of a row, or its switch.
    pub fn check(&mut self, c: usize, r: usize) -> Did {
        let Some(Card { id, body: Body::List { rows, .. }, .. }) = self.page.cards.get_mut(c) else { return Did::Nothing };
        let Some(row) = rows.get_mut(r) else { return Did::Nothing };
        let Some(now) = row.on.as_mut().or(row.check.as_mut()) else { return Did::Nothing };
        *now = !*now;
        let on = *now;
        Did::Send(PageEvent::Check { card: id.clone(), row: row.id.clone(), on })
    }

    pub fn select(&mut self, c: usize, to: usize) -> Did {
        let Some(card) = self.page.cards.get_mut(c) else { return Did::Nothing };
        let count = match &card.body {
            Body::Chart { series, .. } => series.iter().map(|s| s.values.len()).max().unwrap_or(0),
            Body::Gallery { tiles, .. } => tiles.len(),
            _ => 0,
        };
        match selected(&mut card.body) {
            Some(selected) if count > 0 => {
                let to = to.min(count - 1);
                if selected.replace(to) == Some(to) {
                    Did::Nothing
                } else {
                    Did::Send(PageEvent::Select { card: card.id.clone(), index: to })
                }
            }
            _ => Did::Nothing,
        }
    }

    /// Enter, or a click.
    pub fn activate(&mut self, stop: Stop) -> Did {
        match stop {
            Search(c) => match self.shown[c].first() {
                Some(r) => self.activate(Row(c, *r)),
                None => Did::Nothing,
            },
            Row(..) | RowButton(..) => {
                let mut names = self.names(stop).into_iter();
                let (card, row) = (names.next().unwrap_or_default(), names.next().unwrap_or_default());
                Did::Send(PageEvent::Row { card, row, button: names.next() })
            }
            Head(c, column) => {
                let down = matches!(self.sort.get(&self.page.cards[c].id), Some((old, false)) if *old == column);
                self.sort.insert(self.page.cards[c].id.clone(), (column, down));
                let before = self.had();
                self.settle(before, true);
                Did::Nothing
            }
            Field(c, f) => match self.field(c, f).map(|f| &f.input) {
                Some(Input::Switch(on)) => self.set(c, f, (!on).into()),
                Some(Input::Choice { .. }) => self.step(c, f, 1),
                Some(Input::Folder(path) | Input::File(path)) if path.is_empty() => Did::Pick(c, f),
                // Only its own button says yes to a plugin.
                Some(Input::Text { .. } | Input::Folder(_) | Input::File(_) | Input::Secret { .. }) => match self.page.by == PERMISSIONS {
                    true => self.next_group(true, &|_| Side::Here),
                    false => self.activate(Submit(c)),
                },
                _ => Did::Nothing,
            },
            Submit(c) => {
                let Card { id, body: Body::Form { fields, .. }, .. } = &self.page.cards[c] else { return Did::Nothing };
                // Null when nothing was typed into the field for a secret: the one that is there stays.
                let secrets = &mut self.secrets;
                let mut secret = |field: &str| {
                    let typed = secrets.remove(&(id.clone(), field.into()))?;
                    (!typed.reveal().is_empty()).then(|| Value::from(typed.reveal()))
                };
                let all = fields.iter().map(|f| match f.input {
                    Input::Secret { .. } => (f.id.clone(), secret(&f.id).unwrap_or_default()),
                    _ => (f.id.clone(), value(&f.input)),
                });
                let values: BTreeMap<_, _> = all.collect();
                // The next form counts in full, so that a plugin can empty the fields.
                self.sent.retain(|(card, _), _| card != id);
                Did::Send(PageEvent::Submit { card: id.clone(), values })
            }
            Button(b) => Did::Send(PageEvent::Button(self.page.buttons[b].id.clone())),
            CardButton(c, b) => match self.card_buttons(c).get(b) {
                Some(b) => Did::Send(PageEvent::Button(b.id.clone())),
                None => Did::Nothing,
            },
            Gallery(c) => match &self.page.cards[c] {
                Card { id, body: Body::Gallery { tiles, selected }, .. } => match selected.and_then(|i| tiles.get(i)) {
                    Some(tile) => Did::Send(PageEvent::Row { card: id.clone(), row: tile.id.clone(), button: None }),
                    None => self.select(c, 0),
                },
                _ => Did::Nothing,
            },
            Line(..) | Chart(_) => Did::Nothing,
        }
    }

    /// Left and right in a choice, date or slider. `by` is 10 for the page keys.
    pub fn step(&mut self, c: usize, f: usize, by: i32) -> Did {
        let new: Value = match self.field(c, f).map(|f| &f.input) {
            Some(Input::Choice { value, options }) if !options.is_empty() => {
                let at = options.iter().position(|o| o == value).map_or(-1, |i| i as i32);
                options[(at + by.signum()).rem_euclid(options.len() as i32) as usize].as_str().into()
            }
            Some(Input::Slider { value, min, max, step }) => {
                let step = if *step > 0. { exact(*step) } else { exact(max - min) / 100. };
                // Whole steps from the start, so that errors don't add up.
                (exact(*min) + (((exact(*value) - exact(*min)) / step).round() + by as f64) * step).into()
            }
            Some(Input::Date(date)) => {
                let new = match date.parse::<Date>() {
                    Ok(d) if by.abs() == 10 => d.checked_add(by.signum().months()).unwrap_or(d),
                    Ok(d) => d.checked_add(by.days()).unwrap_or(d),
                    Err(_) => jiff::ZonedDateTime::now().date(),
                };
                new.to_string().into()
            }
            _ => return Did::Nothing,
        };
        self.set(c, f, new)
    }

    /// The pointer at a place of a slider, from 0 to 1. It stops at the same values as the keys.
    pub fn slide(&mut self, c: usize, f: usize, to: f32) -> Did {
        let Some(Input::Slider { min, max, step, .. }) = self.field(c, f).map(|f| &f.input) else { return Did::Nothing };
        let (min, wide) = (exact(*min), exact(*max) - exact(*min));
        let step = if *step > 0. { exact(*step) } else { wide / 100. };
        let new = min + (exact(to) * wide / step).round() * step;
        self.set(c, f, new.into())
    }

    // ---------- keys ----------

    /// `side`: where things are for the user right now.
    pub fn key(&mut self, control: bool, shift: bool, key: &str, side: Sides) -> Did {
        if (control, shift, key) == (false, false, "escape") {
            return Did::Close;
        }
        let still = self.stir();
        let waits = matches!(key, "enter" | "space") && self.focus.is_some_and(|s| !self.counts(s, still));
        if self.guarded() || waits || self.only_led(key) {
            return Did::Nothing;
        }
        let tabs = self.page.tabs.len();
        match (control, shift, key) {
            (true, _, "tab") if tabs > 0 => return self.tab((self.page.tab + if shift { tabs - 1 } else { 1 }) % tabs),
            (true, false, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9") if tabs > 0 => {
                return self.tab(key.parse().unwrap_or(1) - 1);
            }
            (false, _, "tab") => return self.next_group(!shift, side),
            _ if self.too_soon(key) => return Did::Nothing,
            _ => {}
        }
        if let Some(stop) = self.focus
            && let Some(many) = self.typing(stop)
        {
            return match (control, shift, key) {
                (false, false, "enter") if !many => self.press(stop, side),
                (true, false, "enter") => self.press(stop, side),
                (false, false, "up" | "down") if !many => self.go(key, side),
                (false, false, "pageup") if !many => Did::Scroll(-0.85),
                (false, false, "pagedown") if !many => Did::Scroll(0.85),
                _ => Did::Pass,
            };
        }
        if let Some(stop) = self.focus.filter(|_| !control && !shift)
            && let Some(did) = self.used(stop, key, side)
        {
            return did;
        }
        // A key the page asked for.
        let name = if control { format!("ctrl-{key}") } else { key.to_string() };
        if !shift && self.page.keys.iter().any(|k| k.0.eq_ignore_ascii_case(&name)) {
            return Did::Send(PageEvent::Key(name));
        }
        match (control, shift, key, self.focus) {
            (false, false, "space", Some(stop)) => self.press(stop, side),
            (false, false, "up" | "down" | "left" | "right", _) => self.go(key, side),
            (false, false, "pageup", _) => Did::Scroll(-0.85),
            (false, false, "pagedown", _) => Did::Scroll(0.85),
            _ => Did::Pass,
        }
    }

    /// Enter or a space. It never presses what isn't in sight: then the focus goes there, and with it the page (`Panel::page_did`).
    fn press(&mut self, stop: Stop, side: Sides) -> Did {
        // In a field for text it is the button of the form that is pressed, and in a search the first row.
        let does = match stop {
            Search(c) => self.shown[c].first().map(|r| Row(c, *r)),
            Field(c, f) => match self.field(c, f).map(|f| &f.input) {
                Some(Input::Folder(path) | Input::File(path)) if path.is_empty() => None,
                _ if self.typing(stop).is_none() || self.page.by == PERMISSIONS => None,
                _ => Some(Submit(c)).filter(|s| self.places.iter().any(|p| p.stop == *s)),
            },
            _ => None,
        };
        for thing in [Some(stop), does].into_iter().flatten() {
            if side(thing) != Side::Here {
                return self.lead(thing);
            }
        }
        self.activate(stop)
    }

    /// Keys that mean something to what has the focus. They come before those the page asked for.
    fn used(&mut self, stop: Stop, key: &str, side: Sides) -> Option<Did> {
        // Nor does any other key change a field that nobody sees.
        if let Field(..) = stop
            && side(stop) != Side::Here
        {
            return matches!(key, "enter" | "space" | "left" | "right" | "backspace" | "delete").then_some(Did::Nothing);
        }
        if key == "enter" {
            // These have keys of their own. Whoever presses Enter means the button of the form, so that is where it goes first.
            if let Field(c, f) = stop
                && matches!(self.field(c, f)?.input, Input::Switch(_) | Input::Choice { .. } | Input::Slider { .. } | Input::Date(_))
                && self.places.iter().any(|p| p.stop == Submit(c))
            {
                return Some(self.lead(Submit(c)));
            }
            return Some(self.press(stop, side));
        }
        Some(match stop {
            Row(c, r) if key == "space" => match &self.page.cards[c].body {
                Body::List { rows, .. } if rows[r].on.is_some() || rows[r].check.is_some() => match side(stop) {
                    Side::Here => self.check(c, r),
                    _ => Did::Nothing,
                },
                _ => return None,
            },
            Chart(c) => {
                let Body::Chart { selected, .. } = &self.page.cards[c].body else { return None };
                match (key, *selected) {
                    ("left", at) => self.select(c, at.unwrap_or(1).saturating_sub(1)),
                    ("right", at) => self.select(c, at.map_or(0, |i| i + 1)),
                    ("home", _) => self.select(c, 0),
                    ("end", _) => self.select(c, usize::MAX),
                    _ => return None,
                }
            }
            Gallery(c) => {
                let Card { id, body: Body::Gallery { tiles, selected }, .. } = &self.page.cards[c] else { return None };
                let (at, last) = (selected.unwrap_or(0), tiles.len() - 1);
                let across = self.across.get(id).copied().unwrap_or(1);
                let to = match key {
                    _ if selected.is_none() && matches!(key, "left" | "right" | "up" | "down") => 0,
                    "left" => at.saturating_sub(1),
                    "right" => at + 1,
                    // Beyond the first and last row are the other cards.
                    "up" => at.checked_sub(across)?,
                    "down" if at / across < last / across => at + across,
                    "home" => 0,
                    "end" => last,
                    _ => return None,
                };
                self.select(c, to)
            }
            Field(c, f) => match (key, &self.field(c, f)?.input) {
                ("space", Input::Switch(_)) => self.activate(stop),
                ("left", Input::Choice { .. } | Input::Slider { .. } | Input::Date(_)) => self.step(c, f, -1),
                ("right", Input::Choice { .. } | Input::Slider { .. } | Input::Date(_)) => self.step(c, f, 1),
                ("pageup", Input::Slider { .. }) | ("pagedown", Input::Date(_)) => self.step(c, f, 10),
                ("pagedown", Input::Slider { .. }) | ("pageup", Input::Date(_)) => self.step(c, f, -10),
                ("backspace" | "delete", Input::Date(_)) => self.set(c, f, "".into()),
                _ => return None,
            },
            _ => return None,
        })
    }

    fn next_group(&mut self, forward: bool, side: Sides) -> Did {
        let at = self.places.iter().find(|p| Some(p.stop) == self.focus).map(|p| p.group);
        let to = match (at, forward) {
            (Some(g), true) => self.places.iter().find(|p| p.group > g).or(self.places.first()),
            (Some(g), false) => self.places.iter().rfind(|p| p.group < g).or(self.places.last()),
            // From where the user is reading, which may be in the middle of a list.
            (None, true) => {
                self.focus = self.next(side);
                return Did::Nothing;
            }
            (None, false) => self.places.iter().rfind(|p| side(p.stop) != Side::Below).or(self.places.last()),
        };
        // The first one of the group, also when coming from below.
        let to = to.and_then(|to| self.places.iter().find(|p| p.group == to.group));
        self.focus = to.map(|p| p.stop).or(self.focus);
        Did::Nothing
    }

    /// The first one from where the user is reading.
    fn next(&self, side: Sides) -> Option<Stop> {
        self.places.iter().find(|p| side(p.stop) != Side::Above).or(self.places.first()).map(|p| p.stop)
    }

    fn go(&mut self, key: &str, side: Sides) -> Did {
        let forward = matches!(key, "down" | "right");
        let sideways = matches!(key, "left" | "right");
        let scroll = if sideways { Did::Nothing } else { Did::Scroll(if forward { 0.1 } else { -0.1 }) };
        let Some(at) = self.places.iter().position(|p| Some(p.stop) == self.focus) else {
            // What lies before the next one is read first.
            let here = |p: &&Place| side(p.stop) == Side::Here;
            let line = |p: &Place| self.places.iter().find(|o| (o.group, o.line) == (p.group, p.line)).map(|p| p.stop);
            self.focus = if forward { self.places.iter().find(here) } else { self.places.iter().rfind(here) }.and_then(line);
            return if self.focus.is_none() { scroll } else { Did::Nothing };
        };
        let (all, here) = (&self.places, &self.places[at]);
        let line = |p: &Place| (p.group, p.line);
        // Where the line of this place starts.
        let start = |at: usize| all[..at].iter().rposition(|p| line(p) != line(&all[at])).map_or(0, |i| i + 1);
        let to = if sideways {
            let next = if forward { all.get(at + 1) } else { at.checked_sub(1).map(|i| &all[i]) };
            next.filter(|p| line(p) == line(here)).or_else(|| match (here.column, forward) {
                (0, true) => all.iter().find(|p| p.column == 1),
                (1, false) => all.iter().find(|p| p.column == 0),
                _ => None,
            })
        } else {
            let next = if forward { (at..all.len()).find(|i| line(&all[*i]) != line(here)) } else { start(at).checked_sub(1).map(start) };
            next.map(|first| {
                // From a button of a row to the same one of the next row, but into another group at its start.
                let along = if all[first].group == here.group { at - start(at) } else { 0 };
                all[first..].iter().take(along + 1).take_while(|p| line(p) == line(&all[first])).last().unwrap_or(&all[first])
            })
        };
        match to {
            Some(p) => self.focus = Some(p.stop),
            None => return scroll,
        }
        Did::Nothing
    }

    /// Where Tab goes, as long as nothing has the focus.
    pub fn tab_goes(&self, side: Sides) -> Option<&'static str> {
        if self.focus.is_some() || self.takes_all() {
            return None;
        }
        Some(match self.next(side)? {
            Search(_) => "to the search",
            Field(..) | Submit(_) => "to the form",
            Row(..) | RowButton(..) => "to the list",
            Head(..) | Line(..) => "to the table",
            Chart(_) => "to the chart",
            Gallery(_) => "to the pictures",
            CardButton(..) | Button(_) => "to the buttons",
        })
    }

    /// The key that does the most for what has the focus.
    pub fn hint(&self) -> Option<(&'static str, &'static str)> {
        if self.takes_all() {
            return None;
        }
        let hint = match self.focus? {
            Row(c, r) => match &self.page.cards[c].body {
                Body::List { rows, .. } if rows[r].on.is_some() => ("Space", "switch"),
                Body::List { rows, .. } if rows[r].check.is_some() => ("Space", "tick"),
                _ => ("Enter", "choose"),
            },
            Chart(_) => ("← →", "move"),
            Gallery(_) => ("Enter", "choose"),
            Head(..) => ("Enter", "sort"),
            Search(_) => ("Enter", "first one"),
            Line(..) => return None,
            RowButton(..) | Submit(_) | CardButton(..) | Button(_) => ("Enter", "press"),
            Field(c, f) => match &self.field(c, f)?.input {
                Input::Switch(_) => ("Space", "switch"),
                Input::Choice { .. } | Input::Slider { .. } => ("← →", "change"),
                Input::Date(_) => ("← → PgUp PgDn", "day, month"),
                Input::Text { lines: 2.., .. } => ("Ctrl Enter", "send"),
                Input::Folder(p) | Input::File(p) if p.is_empty() => ("Enter", "look for one"),
                _ => ("Enter", "send"),
            },
        };
        let named = self.page.keys.iter().any(|(k, _)| k.eq_ignore_ascii_case(hint.0));
        (!named).then_some(hint)
    }
}

/// Sizes and prices sort as numbers when they have the same unit.
type SortKey = (Option<(f64, String)>, String);
fn sort_key(cell: &str) -> SortKey {
    let cell = cell.trim();
    let end = cell.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))).unwrap_or(cell.len());
    (cell[..end].parse().ok().map(|n| (n, cell[end..].trim().to_lowercase())), cell.to_lowercase())
}
fn compare(a: &SortKey, b: &SortKey) -> Ordering {
    // By unit first, so that the order is the same whichever two are compared.
    match (&a.0, &b.0) {
        (Some((x, unit)), Some((y, other))) => unit.cmp(other).then(x.total_cmp(y)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.1.cmp(&b.1),
    }
}

/// How far the value axis of a chart reaches. Bars start at zero.
pub fn range(kind: ChartKind, values: impl Iterator<Item = f32>) -> (f32, f32) {
    let (low, high) = values.filter(|v| v.is_finite()).fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), v| (l.min(v), h.max(v)));
    let (low, high) = match kind {
        _ if low > high => (0., 1.),
        ChartKind::Bars => (low.min(0.), high.max(0.)),
        _ => (low, high),
    };
    if low == high { (low, high + 1.) } else { (low, high) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::page::{Button as PageButton, Row as ListRow, Series, Tile};
    use serde_json::json;

    fn button(id: &str) -> PageButton {
        PageButton { id: id.into(), label: id.into(), tone: Tone::Normal }
    }
    fn card(id: &str, column: u8, body: Body) -> Card {
        Card { id: id.into(), title: String::new(), column, body }
    }
    fn row(id: &str, check: Option<bool>) -> ListRow {
        ListRow { id: id.into(), title: format!("Row {id}"), check, buttons: vec![button("go"), button("remove")], ..ListRow::default() }
    }
    fn list(rows: &[&str], search: bool) -> Card {
        card("list", 0, Body::List { rows: rows.iter().map(|r| row(r, Some(false))).collect(), search, empty: String::new() })
    }
    fn form(fields: Vec<(&str, Input)>) -> Card {
        let field =
            |(id, input): (&str, Input)| FormField { id: id.into(), label: id.into(), help: String::new(), warn: String::new(), input };
        card("form", 1, Body::Form { fields: fields.into_iter().map(field).collect(), submit: "Save".into() })
    }
    fn text(value: &str) -> Input {
        Input::Text { value: value.into(), hint: String::new(), lines: 1 }
    }
    fn page(cards: Vec<Card>) -> Page {
        Page { columns: 2, cards, ..Page::default() }
    }
    /// Everything is in sight, except in the tests that are about that.
    const ALL: fn(Stop) -> Side = |_| Side::Here;
    fn open(page: Page) -> State {
        let mut s = State::new(page);
        s.choose(&ALL);
        s
    }

    fn press(s: &mut State, keys: &str) -> Did {
        let mut last = Did::Nothing;
        for key in keys.split(' ') {
            last = match key.strip_prefix("shift-") {
                Some(key) => s.key(false, true, key, &ALL),
                None => s.key(false, false, key, &ALL),
            };
        }
        last
    }

    #[test]
    fn a_switch_sends_what_a_tick_does_and_wins_over_it() {
        let rows = vec![ListRow { on: Some(true), ..row("a", None) }, ListRow { on: Some(false), ..row("b", Some(true)) }, row("c", None)];
        let mut s = open(page(vec![card("list", 0, Body::List { rows, search: false, empty: String::new() })]));
        let said = |row: &str, on| Did::Send(PageEvent::Check { card: "list".into(), row: row.into(), on });
        assert_eq!((s.check(0, 0), s.check(0, 1), s.check(0, 2)), (said("a", false), said("b", true), Did::Nothing));
        assert_eq!((s.check(0, 0), s.check(0, 1)), (said("a", true), said("b", false)));
        let Body::List { rows, .. } = &s.page.cards[0].body else { panic!() };
        assert_eq!(rows.iter().map(|r| (r.on, r.check)).collect::<Vec<_>>(), [(Some(true), None), (Some(false), Some(true)), (None, None)]);
    }

    #[test]
    fn everything_with_the_keyboard() {
        let chart = Body::Chart {
            kind: ChartKind::Bars,
            series: vec![Series { name: "a".into(), values: vec![Some(1.), None, Some(3.)] }],
            labels: vec![],
            unit: String::new(),
            selected: None,
        };
        let mut p = page(vec![
            form(vec![("name", text("")), ("on", Input::Switch(false))]),
            list(&["a", "b", "c"], false),
            card("chart", 0, chart),
        ]);
        p.buttons = vec![button("one"), button("two")];
        p.tabs = vec!["x".into(), "y".into(), "z".into()];
        p.keys = vec![("space".into(), "Pause".into()), ("n".into(), "New".into())];
        let mut s = open(p);
        let mut at = |keys: &str| {
            press(&mut s, keys);
            s.focus.unwrap()
        };
        // Cards of the left column first, whatever their order in the page.
        assert_eq!(
            [at("up"), at("down"), at("right"), at("right"), at("up"), at("left"), at("left")],
            [Row(1, 0), Row(1, 1), RowButton(1, 1, 0), RowButton(1, 1, 1), RowButton(1, 0, 1), RowButton(1, 0, 0), Row(1, 0)]
        );
        assert_eq!(
            [at("down down down"), at("down"), at("down"), at("down"), at("down"), at("right"), at("right"), at("down")],
            [Chart(2), Field(0, 0), Field(0, 1), Submit(0), Button(0), Button(1), Button(1), Button(1)]
        );
        assert_eq!(
            [at("up"), at("tab"), at("tab"), at("tab"), at("shift-tab"), at("shift-tab")],
            [Submit(0), Button(0), Row(1, 0), Chart(2), Row(1, 0), Button(0)]
        );
        assert_eq!([at("up up left"), at("tab tab right"), at("tab tab right")], [Row(1, 0), Field(0, 0), Submit(0)], "the other column");

        s.focus = Some(Row(1, 1));
        let row =
            |button: Option<&str>| Did::Send(PageEvent::Row { card: "list".into(), row: "b".into(), button: button.map(String::from) });
        assert_eq!(press(&mut s, "enter"), row(None));
        assert_eq!(
            press(&mut s, "space"),
            Did::Send(PageEvent::Check { card: "list".into(), row: "b".into(), on: true }),
            "the row's before the page's"
        );
        assert_eq!(press(&mut s, "space"), Did::Send(PageEvent::Check { card: "list".into(), row: "b".into(), on: false }));
        assert_eq!(press(&mut s, "right right enter"), row(Some("remove")));
        assert_eq!(press(&mut s, "space"), Did::Send(PageEvent::Key("space".into())));
        assert_eq!(press(&mut s, "n"), Did::Send(PageEvent::Key("n".into())));
        assert_eq!((press(&mut s, "m"), press(&mut s, "shift-n")), (Did::Pass, Did::Pass));

        s.focus = Some(Chart(2));
        let select = |index| Did::Send(PageEvent::Select { card: "chart".into(), index });
        assert_eq!(
            [press(&mut s, "right"), press(&mut s, "right"), press(&mut s, "left"), press(&mut s, "left"), press(&mut s, "end")],
            [select(0), select(1), select(0), Did::Nothing, select(2)]
        );

        s.focus = Some(Field(0, 0));
        assert_eq!(
            [press(&mut s, "n"), press(&mut s, "space"), press(&mut s, "left")],
            [Did::Pass, Did::Pass, Did::Pass],
            "text belongs to the field"
        );
        s.typed(Field(0, 0), "Ada");
        let values = |on| BTreeMap::from([("name".to_string(), json!("Ada")), ("on".to_string(), json!(on))]);
        assert_eq!(press(&mut s, "enter"), Did::Send(PageEvent::Submit { card: "form".into(), values: values(false) }));
        assert_eq!(
            press(&mut s, "down space"),
            Did::Send(PageEvent::Change { card: "form".into(), field: "on".into(), value: json!(true) })
        );
        assert_eq!(press(&mut s, "down enter"), Did::Send(PageEvent::Submit { card: "form".into(), values: values(true) }));

        assert_eq!(
            [
                s.key(true, false, "tab", &ALL),
                s.key(true, true, "tab", &ALL),
                s.key(true, true, "tab", &ALL),
                s.key(true, false, "3", &ALL),
                s.key(true, false, "9", &ALL)
            ],
            [Did::Send(PageEvent::Tab(1)), Did::Send(PageEvent::Tab(0)), Did::Send(PageEvent::Tab(2)), Did::Nothing, Did::Nothing]
        );
        assert_eq!(press(&mut s, "escape"), Did::Close);

        let mut empty = open(page(vec![]));
        assert_eq!(
            (press(&mut empty, "down"), press(&mut empty, "enter"), press(&mut empty, "tab"), press(&mut empty, "left")),
            (Did::Scroll(0.1), Did::Pass, Did::Nothing, Did::Nothing)
        );
    }

    #[test]
    fn a_new_version_keeps_what_the_user_did() {
        let version =
            |name: &str, on, rows: &[&str]| page(vec![list(rows, true), form(vec![("name", text(name)), ("on", Input::Switch(on))])]);
        let mut s = open(version("", false, &["a", "b", "c"]));
        assert_eq!(s.focus, Some(Search(0)));
        assert!(s.typed(Field(1, 0), "Ada") && !s.typed(Field(1, 0), "Ada"));
        s.set(1, 1, true.into());
        s.focus = Some(Row(0, 1));

        s.replace(version("", false, &["new", "a", "b", "c"]), false);
        assert_eq!((s.text(Field(1, 0)).as_str(), s.focus), ("Ada", Some(Row(0, 2))), "still on b");
        assert_eq!(value(&s.field(1, 1).unwrap().input), json!(true));
        s.card(list(&["new", "a", "c"], true), false);
        assert_eq!(s.focus, Some(Row(0, 2)), "b is gone, and c in its place");
        s.card(card("unknown", 0, Body::Grid(vec![])), false);
        assert_eq!(s.page.cards.len(), 2);

        s.replace(version("Bob", false, &["c"]), false);
        assert_eq!(s.text(Field(1, 0)), "Bob", "another value than before");
        s.typed(Field(1, 0), "Eve");
        s.activate(Submit(1));
        s.replace(version("Bob", false, &["c"]), false);
        assert_eq!(s.text(Field(1, 0)), "Bob", "after it was sent, the plugin decides");

        s.focus = Some(Search(0));
        s.replace(version("", false, &["one", "two", "three"]), false);
        s.typed(Search(0), "ROW  t");
        assert_eq!(s.shown[0], [1, 2]);
        assert_eq!(press(&mut s, "enter"), Did::Nothing, "another first row than a moment ago");
        s.taken = None;
        assert_eq!(press(&mut s, "enter"), Did::Send(PageEvent::Row { card: "list".into(), row: "two".into(), button: None }));
        assert_eq!((press(&mut s, "down"), s.focus), (Did::Nothing, Some(Row(0, 1))));
        s.replace(page(vec![card("other", 0, Body::Grid(vec![]))]), false);
        assert_eq!(s.focus, None);
    }

    #[test]
    fn nobody_agrees_by_typing_on() {
        let mut p = page(vec![form(vec![("internet", Input::Switch(true)), ("folder", Input::Folder("/tmp".into()))])]);
        p.by = PERMISSIONS.into();
        let mut s = open(p);
        for _ in 0..2 {
            assert_eq!(
                [press(&mut s, "down"), press(&mut s, "enter"), press(&mut s, "tab enter")],
                [Did::Nothing, Did::Nothing, Did::Nothing]
            );
            assert_eq!((s.focus, press(&mut s, "escape")), (None, Did::Close));
            // First nobody has seen it, and then only just.
            wait(&mut s, TICKS - 1);
        }
        wait(&mut s, TICKS);
        assert_eq!([press(&mut s, "enter"), press(&mut s, "space")], [Did::Pass, Did::Pass]);
        assert!(!s.types(), "a space that is held down does nothing here");
        assert_eq!(
            press(&mut s, "down space"),
            Did::Send(PageEvent::Change { card: "form".into(), field: "internet".into(), value: json!(false) })
        );
        assert_eq!((press(&mut s, "down enter"), s.focus), (Did::Nothing, Some(Submit(0))), "in a text field too");
        wait(&mut s, TICKS);
        assert!(matches!(press(&mut s, "enter"), Did::Send(PageEvent::Submit { .. })));
        s.replace(s.page.clone(), false);
        assert_eq!(s.focus, Some(Submit(0)));
        s.reopened();
        assert_eq!((s.focus, press(&mut s, "down")), (None, Did::Nothing));
    }

    #[test]
    fn far_too_much_text_is_left_out() {
        let code = |n: usize| card("code", 0, Body::Code { text: "x\n".repeat(n), language: String::new() });
        let lines = |s: &State| match &s.page.cards[0].body {
            Body::Code { text, .. } => text.lines().count(),
            _ => unreachable!(),
        };
        let mut s = open(page(vec![code(5000)]));
        assert_eq!(lines(&s), 1000);
        s.card(code(3), false);
        assert_eq!(lines(&s), 3);
        s.card(code(5000), false);
        assert_eq!(lines(&s), 1000);
        // The launcher's own question must not lose a word.
        let s = open(Page { by: PERMISSIONS.into(), ..page(vec![code(5000)]) });
        assert_eq!(lines(&s), 5000);
    }

    #[test]
    fn fields_step_by_step() {
        let choice = Input::Choice { value: "b".into(), options: vec!["a".into(), "b".into(), "c".into()] };
        let slider = Input::Slider { value: 0.1, min: 0., max: 0.5, step: 0.1 };
        let mut s = open(page(vec![form(vec![
            ("choice", choice),
            ("slider", slider),
            ("date", Input::Date("2024-01-31".into())),
            ("file", Input::File(String::new())),
        ])]));
        let mut last = |f: usize, keys: &str| {
            s.focus = Some(Field(0, f));
            press(&mut s, keys);
            value(&s.field(0, f).unwrap().input)
        };
        assert_eq!([last(0, "right"), last(0, "right"), last(0, "left")], ["c", "a", "c"]);
        assert_eq!([last(1, "right right"), last(1, "right right right"), last(1, "left"), last(1, "pagedown")], [0.3, 0.5, 0.4, 0.]);
        assert_eq!(
            [last(2, "pagedown"), last(2, "right"), last(2, "left left"), last(2, "backspace")],
            ["2024-02-29", "2024-03-01", "2024-02-28", ""]
        );
        assert_eq!(last(2, "left"), jiff::ZonedDateTime::now().date().to_string().as_str());
        s.focus = Some(Field(0, 3));
        assert_eq!(press(&mut s, "enter"), Did::Pick(0, 3));
        s.typed(Field(0, 3), " /tmp/x ");
        assert_eq!(value(&s.field(0, 3).unwrap().input), "/tmp/x");
        assert!(matches!(press(&mut s, "enter"), Did::Send(PageEvent::Submit { .. })));
        assert_eq!((s.set(0, 0, "z".into()), s.set(0, 1, "z".into())), (Did::Nothing, Did::Nothing));
    }

    /// It is in no `Change` and in no version of the page, comes with `Submit`, and is gone then.
    #[test]
    fn a_secret_leaves_only_when_it_is_sent() {
        let version = |set| page(vec![form(vec![("name", text("")), ("key", Input::Secret { set })])]);
        let sent = |s: &mut State| match s.activate(Submit(0)) {
            Did::Send(PageEvent::Submit { values, .. }) => values["key"].clone(),
            other => panic!("{other:?}"),
        };
        let (key, mut s) = (Field(0, 1), open(version(true)));
        assert_eq!((s.typing(key), s.secret(Field(0, 0))), (Some(false), None));
        assert!(!s.typed(key, "hunter2"), "the plugin doesn't hear of it");
        assert_eq!(s.text(key), "hunter2", "the field keeps it");
        assert!(!format!("{:?} {:?}", s.page, s.change(0, 1)).contains("hunter2"));
        s.replace(version(true), false);
        assert_eq!(s.text(key), "hunter2", "a new version of the page takes nothing away");
        assert_eq!((sent(&mut s), s.text(key)), (json!("hunter2"), String::new()));
        assert_eq!((sent(&mut s), s.secrets.len()), (Value::Null, 0), "nothing new was typed");

        s.typed(key, "");
        assert_eq!(sent(&mut s), Value::Null, "nor is emptying the field a new one");
        s.typed(key, "hunter3");
        s.forget_secrets();
        assert_eq!(sent(&mut s), Value::Null);
        // Another kind of field with its name must not show it.
        s.typed(key, "hunter4");
        s.replace(page(vec![form(vec![("name", text("")), ("key", text(""))])]), false);
        s.replace(version(false), false);
        assert_eq!((s.text(key), sent(&mut s)), (String::new(), Value::Null));
    }

    /// "Restore this backup?": Enter must not switch off the first part of it.
    #[test]
    fn enter_on_a_switch_goes_to_the_button() {
        let choice = Input::Choice { value: "a".into(), options: vec!["a".into(), "b".into()] };
        for input in [Input::Switch(true), choice, Input::Date("2026-12-24".into())] {
            let mut s = open(page(vec![form(vec![("one", input.clone()), ("two", Input::Switch(false))])]));
            assert_eq!(s.focus, Some(Field(0, 0)));
            assert_eq!((press(&mut s, "enter"), s.focus), (Did::Nothing, Some(Submit(0))));
            assert_eq!(s.field(0, 0).unwrap().input, input, "nothing has changed");
            assert!(matches!(press(&mut s, "enter"), Did::Send(PageEvent::Submit { .. })));
            // Without a button it does what it can.
            let mut all = page(vec![form(vec![("one", Input::Switch(true))])]);
            let Body::Form { submit, .. } = &mut all.cards[0].body else { unreachable!() };
            submit.clear();
            let off = Did::Send(PageEvent::Change { card: "form".into(), field: "one".into(), value: json!(false) });
            assert_eq!(press(&mut open(all), "enter"), off);
        }
    }

    #[test]
    fn a_page_that_wants_every_key() {
        let mut p = page(vec![form(vec![("name", text("")), ("on", Input::Switch(true))])]);
        (p.all_keys, p.buttons) = (true, vec![button("again")]);
        let mut s = open(p.clone());
        assert_eq!((s.focus, s.takes_all(), s.hint()), (None, true, None), "nothing of it has the focus");
        s.focus = Some(Button(0));
        assert!(s.takes_all(), "nor does a click on a button change that");
        s.focus = Some(Field(0, 0));
        assert!(!s.takes_all(), "but a field for typing is one");
        p.by = PERMISSIONS.into();
        assert!(!open(p).takes_all(), "the launcher's own question isn't a game");
    }

    #[test]
    fn a_gallery() {
        let gallery = |selected| {
            let tiles = (0..8).map(|i| Tile { id: format!("t{i}"), ..Tile::default() }).collect();
            card("g", 0, Body::Gallery { tiles, selected })
        };
        let mut s = open(page(vec![gallery(None), form(vec![("a", text(""))])]));
        s.across.insert("g".into(), 3);
        let select = |index| Did::Send(PageEvent::Select { card: "g".into(), index });
        // Three beside each other, and two in the last row.
        for (key, to) in [("right", 0), ("right", 1), ("down", 4), ("down", 7), ("up", 4), ("end", 7), ("left", 6), ("up", 3)] {
            assert_eq!(press(&mut s, key), select(to), "{key}");
        }
        s.card(gallery(None), false);
        assert_eq!(
            press(&mut s, "enter"),
            Did::Send(PageEvent::Row { card: "g".into(), row: "t3".into(), button: None }),
            "it stays chosen"
        );
        s.card(gallery(Some(5)), false);
        assert_eq!((press(&mut s, "down"), press(&mut s, "down"), s.focus), (select(7), Did::Nothing, Some(Field(1, 0))));
    }

    #[test]
    fn tables_and_charts() {
        let cells = ["9 KB", "10 KB", "b", "", "A", "2 MB"];
        let rows = cells.iter().map(|c| vec!["x".into(), c.to_string()]).chain([vec!["short".into()]]).collect();
        let mut s = open(page(vec![card("t", 0, Body::Table { head: vec!["Name".into(), "Size".into()], rows, sort: true })]));
        assert_eq!((s.focus, s.shown[0].len()), (None, 7));
        press(&mut s, "down right enter");
        assert_eq!((s.shown[0].clone(), s.focus), (vec![0, 1, 5, 3, 6, 4, 2], Some(Head(0, 1))));
        press(&mut s, "enter");
        assert_eq!(s.shown[0][..3], [2, 4, 3]);

        let of = |kind, v: &[f32]| range(kind, v.iter().copied());
        assert_eq!(
            [of(ChartKind::Bars, &[2., 4.]), of(ChartKind::Line, &[2., 4.]), of(ChartKind::Bars, &[-2., -1.])],
            [(0., 4.), (2., 4.), (-2., 0.)]
        );
        assert_eq!(
            [of(ChartKind::Bars, &[]), of(ChartKind::Bars, &[0.]), of(ChartKind::Dots, &[3.]), of(ChartKind::Line, &[f32::NAN])],
            [(0., 1.), (0., 1.), (3., 4.), (0., 1.)]
        );
    }

    /// Cards without an id are called by their number, so the one in the same place can be of another kind, with other rows.
    #[test]
    fn any_card_takes_the_place_of_any_other() {
        let words = |all: &[&str]| all.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let list = |rows: &[&str], search| list(rows, search).body;
        let table = |n: usize| Body::Table { head: words(&["a", "b"]), rows: (0..n).map(|_| words(&["1", "2"])).collect(), sort: true };
        let tiles = |n: usize| (0..n).map(|i| Tile { id: i.to_string(), title: "tile".into(), ..Tile::default() }).collect();
        let series = |n: usize| vec![Series { name: "s".into(), values: vec![Some(1.); n] }];
        let chart = |n: usize| {
            let labels = (0..n).map(|i| i.to_string()).collect();
            Body::Chart { kind: ChartKind::Bars, series: series(n), labels, unit: String::new(), selected: n.checked_sub(1) }
        };
        let all = || {
            vec![
                Body::Text(vec![]),
                Body::Grid(vec![]),
                list(&[], true),
                list(&["a"], false),
                list(&["a", "b", "a", "c"], true),
                list(&["c", "b"], true),
                table(0),
                table(1),
                table(5),
                chart(0),
                chart(4),
                Body::Gallery { tiles: tiles(0), selected: None },
                Body::Gallery { tiles: tiles(3), selected: Some(2) },
                form(vec![("name", text("")), ("on", Input::Switch(false))]).body,
                form(vec![]).body,
                Body::Buttons(vec![button("a"), button("go")]),
                Body::Buttons(vec![]),
            ]
        };
        let one = |body| page(vec![card("1", 0, body)]);
        let mut tried = 0;
        for (was, now) in all().into_iter().flat_map(|was| all().into_iter().map(move |now| (was.clone(), now))) {
            let stops: Vec<Stop> = open(one(was.clone())).stops().collect();
            for (stop, how) in stops.into_iter().flat_map(|s| (0..3).map(move |how| (s, how))) {
                let mut s = open(one(was.clone()));
                s.focus = Some(stop);
                if how == 2 {
                    s.leaving(0.);
                }
                // Ahead and back again.
                for body in [now.clone(), was.clone(), now.clone()] {
                    s.replace(one(body), how > 0);
                    assert!(s.focus.is_none_or(|f| s.stops().any(|s| s == f)), "{stop:?}, {how}: {:?} isn't there", s.focus);
                    s.choose(&ALL);
                    s.taken = None;
                    press(&mut s, "space enter");
                }
                tried += 1;
            }
        }
        assert!(tried > 1000, "{tried}");
    }

    /// Below the first cards there is a search, a row that can be ticked, a form and the buttons of the page.
    fn long() -> Page {
        let mut p = page(vec![
            card("text", 0, Body::Text(vec![])),
            list(&["a", "b"], true),
            form(vec![
                ("name", text("")),
                ("on", Input::Switch(false)),
                ("much", Input::Slider { value: 0.5, min: 0., max: 1., step: 0.1 }),
            ]),
        ]);
        p.columns = 1;
        p.buttons = vec![button("next")];
        p
    }

    #[test]
    fn what_is_in_sight_gets_the_focus() {
        let first = |p: &Page, there: fn(Stop) -> bool| {
            let mut s = State::new(p.clone());
            assert_eq!(s.focus, None, "nobody knows yet what can be seen");
            s.choose(&|s| if there(s) { Side::Here } else { Side::Below });
            s.focus
        };
        let mut p = long();
        assert_eq!([first(&p, |_| true), first(&p, |s| s != Search(1))], [Some(Search(1)), Some(Row(1, 0))]);
        assert_eq!(first(&p, |s| matches!(s, Button(_))), None, "nor does a button of the page that isn't its main one");
        p.buttons.push(PageButton { tone: Tone::Accent, ..button("main") });
        assert_eq!(first(&p, |s| matches!(s, Button(_))), Some(Button(1)));
        p.by = PERMISSIONS.into();
        assert_eq!(first(&p, |_| true), None);
        let of = |tone| page(vec![card("b", 0, Body::Buttons(vec![PageButton { tone, ..button("one") }, button("two")]))]);
        assert_eq!(
            [first(&of(Tone::Normal), |_| true), first(&of(Tone::Error), |_| true)],
            [Some(CardButton(0, 0)), Some(CardButton(0, 1))]
        );
    }

    #[test]
    fn nothing_out_of_sight_is_pressed() {
        // What has the focus, a key, and what is pressed once it is in sight. The keys that change a field are among them.
        let all = [
            (Search(1), "enter"),
            (Row(1, 0), "enter"),
            (Row(1, 0), "space"),
            (RowButton(1, 0, 1), "enter"),
            (RowButton(1, 0, 1), "space"),
            (Field(2, 0), "enter"),
            (Field(2, 1), "space"),
            (Field(2, 2), "left"),
            (Submit(2), "enter"),
            (Submit(2), "space"),
            (Button(0), "enter"),
            (Button(0), "space"),
        ];
        for (stop, key) in all {
            for away in [Side::Above, Side::Below] {
                let mut s = open(long());
                let before = s.page.clone();
                s.focus = Some(stop);
                for control in [false, true] {
                    assert_eq!(s.key(control && s.typing(stop).is_some(), false, key, &|_| away), Did::Nothing, "{stop:?} {key}");
                }
                assert_eq!((s.focus, &s.page), (Some(stop), &before), "it is only brought into view");
                assert!(matches!(press(&mut s, key), Did::Send(_)), "{stop:?} {key}");
            }
        }
        let mut s = open(long());
        s.focus = Some(Field(2, 2));
        assert_eq!(s.key(false, false, "pageup", &|_| Side::Above), Did::Scroll(-0.85), "nor does it change the slider");
        // In a text field Enter presses something else, which has to be in sight as well.
        for (stop, does) in [(Search(1), Row(1, 0)), (Field(2, 0), Submit(2))] {
            let mut s = open(long());
            s.focus = Some(stop);
            assert_eq!(s.key(false, false, "enter", &|s| if s == stop { Side::Here } else { Side::Below }), Did::Nothing);
            assert_eq!(s.focus, Some(does));
        }
    }

    #[test]
    fn tab_and_arrows_begin_where_the_user_reads() {
        let mut s = State::new(long());
        let below = |s| if let Search(_) | Row(..) | RowButton(..) = s { Side::Above } else { Side::Below };
        assert_eq!((s.key(false, false, "down", &below), s.focus), (Did::Scroll(0.1), None), "what lies before it is read first");
        let form = |s| if let Field(..) = s { Side::Here } else { below(s) };
        assert_eq!((s.key(false, false, "down", &form), s.focus), (Did::Nothing, Some(Field(2, 0))));
        s.focus = None;
        assert_eq!((s.key(false, false, "tab", &below), s.focus), (Did::Nothing, Some(Field(2, 0))));
        s.focus = None;
        assert_eq!([s.tab_goes(&ALL), s.tab_goes(&below)], [Some("to the search"), Some("to the form")]);
        assert_eq!((s.key(false, true, "tab", &below), s.focus), (Did::Nothing, Some(Row(1, 0))));
        assert_eq!(s.tab_goes(&ALL), None);
    }

    /// Rows, buttons and fields that go away while the focus is on them.
    #[test]
    fn what_news_takes_away() {
        let own = |s: &mut State, card: Card| {
            s.leaving(0.);
            s.card(card, true);
            s.focus
        };
        let shown = |stop| {
            let mut s = open(page(vec![list(&["a", "b", "c"], false)]));
            s.focus = Some(stop);
            s
        };
        let go = |row: &str, button: Option<&str>| {
            Did::Send(PageEvent::Row { card: "list".into(), row: row.into(), button: button.map(String::from) })
        };
        // After the user's own press the same button of the next row has the focus, or of the one before it if that was the last.
        let mut s = shown(RowButton(0, 1, 1));
        assert_eq!(own(&mut s, list(&["a", "c"], false)), Some(RowButton(0, 1, 1)));
        assert_eq!(press(&mut s, "enter"), go("c", Some("remove")), "at once");
        assert_eq!(own(&mut s, list(&["a"], false)), Some(RowButton(0, 0, 1)));
        let mut other = list(&["x"], false);
        let Body::List { rows, .. } = &mut other.body else { unreachable!() };
        rows[0].buttons.remove(1);
        assert_eq!(own(&mut s, other), Some(Row(0, 0)), "it has no such button");
        // News never leads to a button, and for a moment nothing is pressed.
        for answer in [false, true] {
            let mut s = shown(RowButton(0, 1, 1));
            s.card(list(&["a", "c"], false), answer);
            assert_eq!((s.focus, press(&mut s, "enter"), press(&mut s, "space")), (Some(Row(0, 1)), Did::Nothing, Did::Nothing));
            assert_eq!((press(&mut s, "up"), s.focus, press(&mut s, "enter")), (Did::Nothing, Some(Row(0, 0)), Did::Nothing));
            s.taken = s.taken.map(|t| t - GUARD);
            assert_eq!(press(&mut s, "enter"), go("a", None));
        }
        // What was pressed long ago, or something else in that row.
        let mut s = shown(RowButton(0, 1, 1));
        s.leaving(0.);
        s.pressed.as_mut().unwrap().when -= OWN;
        s.card(list(&["a", "c"], false), true);
        assert_eq!(s.focus, Some(Row(0, 1)));
        let mut s = shown(RowButton(0, 1, 0));
        s.leaving(0.);
        s.focus = Some(RowButton(0, 1, 1));
        s.card(list(&["a", "c"], false), true);
        assert_eq!(s.focus, Some(Row(0, 1)));

        // Buttons between the cards, and fields. The page has a key of its own, which somebody may be typing.
        let inside = |ids: &[&str]| card("inside", 0, Body::Buttons(ids.iter().map(|i| button(i)).collect()));
        let mut p = page(vec![inside(&["a", "b"]), form(vec![("one", text("")), ("two", text(""))])]);
        p.keys = vec![("d".into(), "Delete".into())];
        for (stop, new) in [(CardButton(0, 0), inside(&["b"])), (Field(1, 0), form(vec![("two", text(""))]))] {
            let mut s = open(p.clone());
            s.focus = Some(stop);
            s.card(new, false);
            assert_eq!((s.focus, s.fresh, press(&mut s, "enter"), press(&mut s, "d")), (None, false, Did::Nothing, Did::Nothing));
            press(&mut s, "tab");
            assert!(s.focus.is_some());
        }
        // The user's own press, but what is there now destroys something.
        let mut s = open(p);
        s.focus = Some(CardButton(0, 0));
        let empty = card("inside", 0, Body::Buttons(vec![PageButton { tone: Tone::Error, ..button("empty") }]));
        assert_eq!((own(&mut s, empty), s.fresh), (None, true));
    }

    #[test]
    fn rows_that_get_another_id_with_the_time() {
        let timers = |all: &[&str]| {
            let rows = all.iter().map(|t| ListRow { id: t.to_string(), title: t.to_string(), check: None, ..row("", None) }).collect();
            card("list", 0, Body::List { rows, search: true, empty: String::new() })
        };
        let mut s = open(page(vec![timers(&["Tea 5 s", "Eggs 70 s", "Rice 90 s"])]));
        for stop in [Search(0), Row(0, 1), RowButton(0, 1, 1)] {
            s.focus = Some(stop);
            s.card(timers(&["Tea 4 s", "Eggs 69 s", "Rice 89 s"]), false);
            assert_eq!((s.focus, s.taken), (Some(stop), None));
            s.card(timers(&["Tea 5 s", "Eggs 70 s", "Rice 90 s"]), false);
        }
        s.card(timers(&["Tea 4 s", "Rice 89 s"]), false);
        assert_eq!((s.focus, s.taken.is_some()), (Some(Row(0, 1)), true));
    }

    #[test]
    fn rows_with_names_of_their_own_that_differ_only_in_a_number() {
        let orders = |from: usize, n: usize| {
            let rows = (from..from + n).map(|i| ListRow { id: format!("o{i}"), title: format!("Order {i}"), ..row("", None) }).collect();
            card("list", 0, Body::List { rows, search: false, empty: String::new() })
        };
        for n in [1, 5] {
            for stop in [Row(0, 0), RowButton(0, 0, 1)] {
                let mut s = open(page(vec![orders(101, n)]));
                s.focus = Some(stop);
                s.card(orders(101 + n, n), false);
                assert_eq!((s.focus, s.taken.is_some()), (Some(Row(0, 0)), true), "another order, so Enter waits, and not on its button");
                assert_eq!(press(&mut s, "enter"), Did::Nothing);
            }
        }
    }

    /// Without ids of their own they are called what they say.
    #[test]
    fn rows_that_say_the_same() {
        let all = |names: &[&str]| list(names, false);
        let mut s = open(page(vec![all(&["milk", "milk", "tea"])]));
        for (stop, new, to) in [
            (Row(0, 1), &["milk", "milk", "tea"][..], Row(0, 1)),
            (RowButton(0, 1, 1), &["milk", "milk", "eggs"], RowButton(0, 1, 1)),
            (RowButton(0, 1, 1), &["bread", "milk", "milk", "tea"], RowButton(0, 2, 1)),
            (Row(0, 0), &["bread", "milk", "milk", "tea"], Row(0, 1)),
            (Row(0, 1), &["milk", "tea"], Row(0, 0)),
        ] {
            s.replace(page(vec![all(&["milk", "milk", "tea"])]), false);
            s.focus = Some(stop);
            s.card(all(new), false);
            assert_eq!((s.focus, s.taken), (Some(to), None), "{stop:?} {new:?}");
        }
    }

    /// "Up" takes a row to the top, where it has no such button any more. The next key is for this row, not for the one that stands in its place now.
    #[test]
    fn a_row_that_moves_and_loses_the_button() {
        let rows = |all: &[(&str, &str)]| {
            let row = |(id, press): &(&str, &str)| ListRow {
                id: (*id).into(),
                title: (*id).into(),
                buttons: vec![button(press)],
                ..ListRow::default()
            };
            card("order", 0, Body::List { rows: all.iter().map(row).collect(), search: false, empty: String::new() })
        };
        for own in [true, false] {
            let mut s = open(page(vec![rows(&[("a", "up"), ("b", "up"), ("c", "up")])]));
            s.focus = Some(RowButton(0, 2, 0));
            if own {
                s.leaving(0.);
            }
            s.card(rows(&[("c", "normal"), ("a", "up"), ("b", "up")]), own);
            assert_eq!(s.focus, Some(Row(0, 0)));
            // One that is gone altogether leaves its place, as before.
            s.focus = Some(RowButton(0, 1, 0));
            if own {
                s.leaving(0.);
            }
            s.card(rows(&[("c", "normal"), ("b", "up")]), own);
            assert_eq!(s.focus, Some(if own { RowButton(0, 1, 0) } else { Row(0, 1) }));
        }
    }

    /// The list changes between the two halves of a click. What lies there then isn't what was clicked.
    #[test]
    fn a_click_ends_on_what_it_began_on() {
        let mut s = open(page(vec![list(&["a", "b", "c"], false), form(vec![("one", text("")), ("two", text(""))])]));
        let down: Vec<Had> = [Row(0, 1), RowButton(0, 1, 0), Field(1, 1), Submit(1)].iter().map(|d| s.had_at(*d).unwrap()).collect();
        let again = |s: &State| down.iter().map(|d| s.again(d)).collect::<Vec<_>>();
        assert_eq!(again(&s), [Some(Row(0, 1)), Some(RowButton(0, 1, 0)), Some(Field(1, 1)), Some(Submit(1))]);
        s.card(list(&["a", "c"], false), false);
        s.card(form(vec![("two", text(""))]), false);
        assert_eq!(again(&s), [None, None, Some(Field(1, 0)), Some(Submit(1))], "c lies in the place of b");
    }

    #[test]
    fn buttons_in_the_page() {
        let inside = |ids: &[&str]| card("inside", 0, Body::Buttons(ids.iter().map(|i| button(i)).collect()));
        let mut all = page(vec![list(&["a"], false), inside(&["add", "sort", "all"]), form(vec![("name", text(""))])]);
        all.columns = 1;
        let mut s = open(all);
        let pressed = |id: &str| Did::Send(PageEvent::Button(id.into()));
        assert_eq!((press(&mut s, "down"), s.focus), (Did::Nothing, Some(CardButton(1, 0))));
        assert_eq!(
            [press(&mut s, "enter"), press(&mut s, "right space"), press(&mut s, "right right enter")],
            ["add", "sort", "all"].map(pressed)
        );
        assert_eq!([press(&mut s, "left"), press(&mut s, "up")], [Did::Nothing, Did::Nothing]);
        assert_eq!(s.focus, Some(Row(0, 0)));
        assert_eq!((press(&mut s, "tab right"), s.focus), (Did::Nothing, Some(CardButton(1, 1))));
        // The same button by its id, also when there is another one before it, or when it is in another card.
        s.card(inside(&["new", "add", "sort"]), false);
        assert_eq!(s.focus, Some(CardButton(1, 2)));
        let mut other = inside(&["sort"]);
        other.id = "other".into();
        s.replace(page(vec![inside(&["new"]), other]), false);
        assert_eq!(s.focus, Some(CardButton(1, 0)));
    }

    #[test]
    fn another_page_in_the_same_place() {
        let shelf = |rows: &[&str]| Page { title: "Shelf".into(), buttons: vec![button("new")], ..page(vec![list(rows, false)]) };
        let rename = |row: &str| Page { title: format!("Rename {row}"), ..page(vec![form(vec![("name", text(row))])]) };
        let mut s = open(shelf(&["a", "b", "c"]));
        press(&mut s, "down right");
        assert_eq!(s.focus, Some(RowButton(0, 1, 0)));
        s.leaving(120.);
        assert_eq!((s.replace(rename("b"), true), s.fresh, s.focus), (Came::Next, true, None));
        s.choose(&ALL);
        s.leaving(0.);
        // Renamed: the row is another one by its id and its title.
        assert_eq!((s.replace(shelf(&["a", "new", "c"]), true), s.focus), (Came::Back(120.), Some(Row(0, 1))));
        assert!(s.left.is_empty());

        // The same button, if it is still there.
        press(&mut s, "right right");
        s.leaving(0.);
        s.replace(rename("new"), true);
        s.leaving(0.);
        assert_eq!((s.replace(shelf(&["z", "a", "new", "c"]), true), s.focus), (Came::Back(0.), Some(RowButton(0, 2, 1))));
        // From a question that is only a title, on which nothing has the focus.
        s.leaving(80.);
        assert_eq!(
            (s.replace(Page { title: "Delete new?".into(), buttons: vec![button("yes")], ..page(vec![]) }, true), s.focus),
            (Came::Next, None)
        );
        s.choose(&ALL);
        s.leaving(0.);
        assert_eq!((s.replace(shelf(&["z", "a", "new", "c"]), true), s.focus), (Came::Back(80.), Some(RowButton(0, 2, 1))));
        // The next part, with the button that was pressed for it.
        s.focus = Some(Button(0));
        s.leaving(300.);
        assert_eq!((s.replace(shelf(&["u", "v", "w"]), true), s.focus, s.fresh), (Came::Next, Some(Button(0)), true));
        s.choose(&|s| if let Button(_) = s { Side::Below } else { Side::Here });
        assert_eq!(s.focus, Some(Row(0, 0)), "it isn't in sight there");
        // News, however much of it is new, when it isn't the answer to anything.
        assert_eq!((s.replace(shelf(&["1", "2", "3"]), false), s.focus), (Came::Same, Some(Row(0, 0))));
        // Another tab always is another page, whatever is on it, and then the same page is the same one again.
        s.page.tabs = vec!["x".into(), "y".into()];
        s.tab(1);
        s.leaving(0.);
        let tab = Page { tabs: s.page.tabs.clone(), tab: 1, ..shelf(&["1", "2", "3"]) };
        assert_eq!([s.replace(tab.clone(), true), s.replace(tab, true)], [Came::Next, Came::Same]);
    }

    /// The launcher's question with a switch, read already.
    fn question() -> State {
        let form = form(vec![("net", Input::Switch(true)), ("copy", Input::Switch(true))]);
        let mut s = open(Page { by: PERMISSIONS.into(), buttons: vec![button(LATER)], ..page(vec![form]) });
        wait(&mut s, TICKS);
        s
    }
    fn wait(s: &mut State, ticks: u8) {
        (0..ticks).for_each(|_| s.tick());
    }

    #[test]
    fn who_types_on_has_not_read_the_question() {
        let mut s = open(Page { by: PERMISSIONS.into(), ..page(vec![form(vec![("net", Input::Switch(true))])]) });
        assert!(!s.stir());
        for name in ["down", "enter", "a", "space", "tab"] {
            wait(&mut s, TICKS - 1); // Together far more than the time that is needed.
            assert!(s.guarded());
            press(&mut s, name);
        }
        wait(&mut s, TICKS - 1);
        s.stir(); // A key that is held down, or a click.
        wait(&mut s, TICKS - 1);
        assert!(s.guarded());
        assert_eq!(s.key(false, false, "escape", &ALL), Did::Close, "a no counts at once");
        wait(&mut s, 1);
        s.stir();
        assert!(!s.guarded(), "it has been read");
        press(&mut s, "tab enter");
        assert_eq!(s.focus, Some(Submit(0)));
    }

    /// Whatever was pressed before: only after a pause a button agrees to something.
    #[test]
    fn a_yes_takes_a_pause() {
        let agrees = |did: Did| matches!(did, Did::Send(PageEvent::Submit { .. }));
        for before in ["tab enter", "tab tab", "tab enter enter", "enter tab tab", "tab enter a"] {
            let mut s = question();
            assert!(!agrees(press(&mut s, before)), "{before}");
            s.focus = Some(Submit(0));
            for name in ["enter", "space", "enter"] {
                wait(&mut s, TICKS - 1);
                assert_eq!((press(&mut s, name), s.focus), (Did::Nothing, Some(Submit(0))), "{before}, {name}");
            }
            s.replace(s.page.clone(), true);
            wait(&mut s, TICKS);
            assert!(agrees(press(&mut s, "enter")), "{before}");
        }
        // The same with clicks, which ask before they press.
        let mut s = question();
        let click = |s: &mut State, stop| {
            let still = s.stir();
            s.counts(stop, still)
        };
        assert!(click(&mut s, Submit(0)));
        for _ in 0..5 {
            wait(&mut s, TICKS / 3);
            assert!(!click(&mut s, Submit(0)));
            assert!(click(&mut s, Field(0, 1)), "a switch agrees to nothing");
        }
        wait(&mut s, TICKS);
        assert!(click(&mut s, Submit(0)));
        // A new question. "Not now" counts at once, and nothing else.
        wait(&mut s, TICKS);
        s.replace(Page { by: PERMISSIONS.into(), buttons: vec![button(LATER), button("all")], ..page(vec![]) }, false);
        assert_eq!([Button(0), Button(1), Field(0, 0)].map(|stop| click(&mut s, stop)), [true, false, false]);
        wait(&mut s, TICKS);
        assert_eq!([Button(1), Button(1), Button(0)].map(|stop| click(&mut s, stop)), [true, false, true]);
        // "Not now" with the keyboard doesn't wait either.
        let mut s = question();
        press(&mut s, "tab");
        s.focus = Some(Button(0));
        assert_eq!(press(&mut s, "enter"), Did::Send(PageEvent::Button(LATER.into())));
        // The page of a plugin has no such time.
        let mut s = open(page(vec![form(vec![("net", Input::Switch(true))])]));
        press(&mut s, "tab enter");
        assert!(s.rested() && agrees(press(&mut s, "enter")));
    }

    #[test]
    fn enter_twice_on_what_destroys_something() {
        for (tone, soon) in [(Tone::Normal, true), (Tone::Error, false)] {
            let last = launcher_core::page::Button { tone, ..button("clear") };
            let mut s = open(page(vec![list(&["a"], false), card("last", 0, Body::Buttons(vec![last]))]));
            let later = |s: &mut State, by| s.led = s.led.map(|(stop, t)| (stop, t - by));
            s.focus = Some(CardButton(1, 0));
            assert_eq!(s.key(false, false, "enter", &|_| Side::Below), Did::Nothing, "it only comes into sight");
            for _ in 0..3 {
                later(&mut s, GUARD * 3 / 4);
                assert_eq!(matches!(press(&mut s, "enter"), Did::Send(_)), soon);
            }
            later(&mut s, GUARD);
            assert!(matches!(press(&mut s, "enter"), Did::Send(_)));
        }
    }

    #[test]
    fn a_question_that_changes_is_a_new_one() {
        let ask = |what: &str| Page { by: PERMISSIONS.into(), title: what.into(), ..page(vec![form(vec![("net", Input::Switch(true))])]) };
        let mut s = open(ask("Weather"));
        wait(&mut s, TICKS);
        press(&mut s, "tab enter");
        assert_eq!(s.focus, Some(Submit(0)));
        s.replace(ask("Weather"), true);
        assert_eq!(s.focus, Some(Submit(0)));
        assert_eq!(s.replace(ask("Something else"), false), Came::Next, "whatever the reason is that it comes");
        s.choose(&ALL);
        assert_eq!((s.focus, s.guarded()), (None, true));
    }

    #[test]
    fn the_way_back() {
        let mut p = page(vec![card("b", 0, Body::Buttons(vec![button("inside")]))]);
        p.buttons = vec![button("home")];
        for (back, there) in [("home", true), ("inside", true), ("gone", false), ("", false)] {
            p.back = Some(back.into());
            assert_eq!(open(p.clone()).back().is_some(), there, "{back}");
        }
        (p.back, p.by) = (Some("home".into()), PERMISSIONS.into());
        assert_eq!(open(p).back(), None, "Escape is a no to the launcher's own question, and nothing else");
    }
}
