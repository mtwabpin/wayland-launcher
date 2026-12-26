//! The cards of Kolahal's widgets and pages, made of the cards that this launcher has. A plugin describes them in the same way as there;
//! one card can become several here, such as a number, its bar and its smaller numbers.
use super::clock;
use super::marks::{self, Line, Piece};
use super::values::{cells, items, named, number, some, text, time};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};

/// Of a page together. More than that is a mistake of the plugin, and the launcher takes no more either.
const CARDS: usize = 45;
/// One text of a plugin is no more cards than this. Where sentences and tables take turns more often, it stays one card without columns.
const PARTS: usize = 16;
/// Letters beside each other in a table of the window. It cuts off what has no room there, and a text goes on in the next line.
const WIDE: usize = 90;
/// Below one card, or at the end of the page.
const BUTTONS: usize = 18;
const ROWS: usize = 500;
/// Letters of a title together with what stands behind it. More would be cut off, beginning with the end.
const TITLE: usize = 48;
const POINTS: usize = 60;

/// What a tap does. On a computer it is Enter on a row, or a button.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub what: What,
    pub label: String,
    /// Asks for something first.
    pub form: Option<Value>,
    pub danger: bool,
    /// `page = "plugin"`: what it shows lies above this page, and Back returns.
    pub above: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Run(String),
    Link(String),
    /// The other side of a small card.
    Turn(String),
    Back,
}

#[derive(Clone, Default)]
pub struct View {
    pub title: String,
    pub cards: Vec<Value>,
    /// Those of the page itself. The ones of a card are a card of their own below it, see `below`.
    pub buttons: Vec<Value>,
    /// Which of them leads back to what was there before.
    pub back: Option<String>,
    pub tabs: Vec<String>,
    pub tab: usize,
    /// By their ids, see `name`.
    pub actions: Vec<(String, Action)>,
    /// How many have this name, for rows that are the same in everything.
    pub same: BTreeMap<String, usize>,
    /// Goes before the ids of its cards. Another page, or a form, has another one.
    pub under: String,
    /// What each tab does.
    pub views: Vec<Action>,
    /// Something in it moves with the time: seconds until it must be drawn again.
    pub every: Option<f64>,
    /// Every text stays one card, without columns.
    pub flat: bool,
    /// How many cards had no room.
    pub lost: usize,
}

/// What the cards need from outside.
pub struct Around<'a> {
    pub now: i64,
    /// Small cards that show their other side.
    pub turned: &'a BTreeSet<String>,
    /// The parts of the time now in a zone, as `time.parts` gives them.
    pub zone: &'a dyn Fn(&str) -> Result<Value, String>,
}

pub fn action(v: &Value) -> Option<Action> {
    if v.is_array() || !v["1"].is_null() {
        // `{ "Snooze", "snooze 5" }`
        return action(&json!({ "label": named(v, 0, "label"), "args": named(v, 1, "args") }));
    }
    let args = some(&v["args"]).map(|a| match a {
        Value::Array(words) => words.iter().map(text).collect::<Vec<_>>().join(" "),
        a => text(a),
    });
    let what = match (args, some(&v["url"])) {
        (Some(args), _) => What::Run(args),
        (None, Some(url)) => What::Link(text(url)),
        _ => return None,
    };
    Some(Action {
        what,
        label: line(&v["label"]),
        form: some(&v["form"]).cloned(),
        danger: v["danger"] == true,
        above: v["page"] == "plugin",
    })
}

/// One line without styles.
fn line(v: &Value) -> String {
    marks::plain(&text(v)).replace('\n', " ").trim().into()
}
/// An emoji or a letter goes before the text. The name of an icon has no picture here.
fn with_icon(icon: &Value, title: String) -> String {
    match icon.as_str() {
        Some(i) if !i.is_empty() && i.chars().count() <= 4 && !i.chars().all(|c| c.is_ascii_lowercase() || c == '_') => {
            format!("{} {title}", line(icon))
        }
        _ => title,
    }
}
fn joined(parts: impl IntoIterator<Item = String>, between: &str) -> String {
    parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(between)
}
fn tone(v: &Value) -> &'static str {
    v.as_str().and_then(|c| marks::tone("", c).ok()).unwrap_or("normal")
}
/// Styled text as the launcher takes it: pieces, with a line break as one of them.
pub fn pieces(lines: Vec<Line>) -> Value {
    let mut all: Vec<Value> = vec![];
    for (i, l) in lines.into_iter().enumerate() {
        if i > 0 {
            all.push("\n".into());
        }
        match l {
            Line::Text(p) | Line::Even(p) => all.extend(p.iter().map(Piece::json)),
            l @ Line::Bar(_) => {
                if let Line::Text(p) = l.flat() {
                    all.extend(p.iter().map(Piece::json));
                }
            }
            Line::Row { cells, .. } => {
                for (i, c) in cells.iter().enumerate() {
                    all.extend((i > 0).then(|| "  ".into()));
                    all.extend(c.iter().map(Piece::json));
                }
            }
        }
    }
    if all.is_empty() { json!([""]) } else { all.into() }
}
/// Whether a table of the window shows all of these rows whole. The window shares its room among the columns by the number of letters in the longest
/// cell of the first 50 rows, 3 to 40. It counts each letter once, also those that are twice as wide.
pub fn fits<'a>(rows: impl Iterator<Item = &'a Value>) -> bool {
    let (mut columns, mut count): (Vec<(usize, usize)>, usize) = (vec![], 0);
    for row in rows {
        for (i, cell) in items(row).iter().enumerate() {
            if i == columns.len() {
                columns.push((3, 0));
            }
            let (cell, (share, needs)) = (text(cell), &mut columns[i]);
            if count < 50 {
                *share = cell.chars().count().clamp(*share, 40);
            }
            *needs = (*needs).max(cell.chars().map(|c| if wide(c) { 2 } else { 1 }).sum());
        }
        count += 1;
    }
    let (room, shares) = ((WIDE + 2).saturating_sub(2 * columns.len()), columns.iter().map(|c| c.0).sum::<usize>());
    count <= 1000 && columns.iter().all(|(share, needs)| needs * shares <= room * share)
}
/// Letters of Chinese, Japanese and Korean, and emoji.
fn wide(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{115f}' | '\u{2e80}'..='\u{303e}' | '\u{3041}'..='\u{a4cf}' | '\u{ac00}'..='\u{d7a3}' | '\u{f900}'..='\u{faff}'
        | '\u{fe30}'..='\u{fe6f}' | '\u{ff00}'..='\u{ff60}' | '\u{ffe0}'..='\u{ffe6}' | '\u{1f300}'..='\u{1f64f}' | '\u{1f680}'..='\u{1f6ff}'
        | '\u{1f900}'..='\u{1faff}' | '\u{20000}'..='\u{3fffd}')
}
fn dim(text: impl Into<String>) -> Value {
    json!({ "text": text.into(), "tone": "dim" })
}

/// The id of an action: from what it is, never from where it stands. When a page is drawn again, the window keeps the focus on what has the same id,
/// and it can send a click that was meant for the page before. That one does the same thing, or nothing. Only a button of the page with a label of its
/// own does what it does now, see `button`.
fn name(what: &[&str]) -> String {
    let mut all = DefaultHasher::new();
    what.hash(&mut all);
    format!("a{:016x}", all.finish())
}
/// The id of something in a row: what it does and what the row says, each for itself. The window knows this form, see its page/same.rs: a row that does the
/// same stays the same one when only the numbers in it change, such as the time that is left.
fn row_name(row: &str, does: &str) -> String {
    format!("{}~{}", name(&["row", does]), name(&["says", row]))
}
/// What the user reads in a row.
fn said(row: &Value) -> String {
    json!([row["title"], row["subtitle"], row["note"]]).to_string()
}
/// What a card is for the window.
const KINDS: &[&str] = &["list", "form", "table", "stat", "chart", "progress", "grid", "image", "text", "buttons"];

/// The name of a button that keeps it when its values change: its label.
fn by_label(a: &Action) -> String {
    name(&["button", &a.label, asks(a)])
}
/// The name of a button that is another one as soon as it does something else.
fn by_what(a: &Action) -> String {
    name(&["does", &a.label, &format!("{:?}", a.what), asks(a)])
}
fn asks(a: &Action) -> &'static str {
    if a.form.is_some() { "asks" } else { "" }
}

impl View {
    /// One in a row that says this. A number is only for rows that are the same in everything: then it doesn't matter which one it is.
    fn act(&mut self, row: &str, a: Action) -> String {
        let id = self.free(row_name(row, &format!("{a:?}")));
        self.actions.push((id.clone(), a));
        id
    }
    /// The same name again gets a number.
    fn free(&mut self, id: String) -> String {
        let n = self.same.entry(id.clone()).or_default();
        *n += 1;
        if *n == 1 { id } else { format!("{id}-{n}") }
    }
    pub fn action(&self, id: &str) -> Option<&Action> {
        self.actions.iter().find(|(name, _)| name == id).map(|(_, a)| a)
    }
    /// One more below the card at hand, or at the end of the page. The same one isn't there twice.
    ///
    /// Its label is its name, so that it keeps the focus when its values change, such as “+ 1” or “I knew it”. So a click that comes late, or the second one of
    /// a double click, does what the button does by then. That isn't good enough for one that deletes (`danger`) or opens something, and for two with the
    /// same label: they are named by what they do as well. And one that asks first is never the same as one that doesn't.
    pub fn button(&mut self, a: Action, tone: &str) {
        self.button_as(None, a, tone);
    }
    /// `role`: for one that stays the same although its label changes, such as “‹ May”.
    fn button_as(&mut self, role: Option<&str>, mut a: Action, tone: &str) {
        if a.label.is_empty() {
            a.label = match &a.what {
                What::Link(_) => "Open the page".into(),
                _ => "Open".into(),
            };
        }
        let there = |b: &Value| b["id"].as_str().and_then(|id| self.action(id)).is_some_and(|o| o.what == a.what && o.label == a.label);
        if self.buttons.len() >= BUTTONS || self.buttons.iter().any(there) {
            return;
        }
        let id = match role {
            Some(role) => name(&["role", role, asks(&a)]),
            None if self.twin(&a.label) || a.danger || matches!(a.what, What::Link(_)) => by_what(&a),
            None => by_label(&a),
        };
        let (id, label, tone) = (self.free(id), a.label.clone(), if a.danger { "error" } else { tone });
        self.actions.push((id.clone(), a));
        self.buttons.push(json!({ "id": id, "label": label, "tone": tone }));
    }
    /// Is there a button with this label already? Then its label is no longer enough as its name either.
    fn twin(&mut self, label: &str) -> bool {
        let of_cards = self.cards.iter().filter_map(|c| c["buttons"].as_array()).flatten();
        let there: Vec<String> =
            of_cards.chain(&self.buttons).filter(|b| b["label"] == label).filter_map(|b| b["id"].as_str().map(String::from)).collect();
        for old in &there {
            let Some(at) = self.actions.iter().position(|(id, a)| id == old && *id == by_label(a)) else { continue };
            let new = self.free(by_what(&self.actions[at].1));
            self.actions[at].0 = new.clone();
            let of_cards = self.cards.iter_mut().filter_map(|c| c.get_mut("buttons")?.as_array_mut()).flatten();
            for b in of_cards.chain(&mut self.buttons).filter(|b| b["id"] == old.as_str()) {
                b["id"] = new.clone().into();
            }
        }
        !there.is_empty()
    }
    /// The way back to what was there before. Escape goes there too.
    pub fn back(&mut self, label: &str) {
        let id = name(&["back", label]);
        self.actions.push((id.clone(), Action { what: What::Back, label: label.into(), form: None, danger: false, above: false }));
        self.buttons.push(json!({ "id": id, "label": label }));
        self.back = Some(id);
    }
    /// What there is to press for a card stands directly below it.
    fn below(&mut self) {
        let buttons = std::mem::take(&mut self.buttons);
        if !buttons.is_empty() {
            self.put("", json!({ "buttons": buttons }));
        }
    }
    /// The window keeps the place, the search and what was typed for a card with the same id. So it is what kind of card it is, and the how manieth of them.
    pub fn put(&mut self, title: &str, body: Value) {
        if self.cards.len() < CARDS {
            self.add(title, body);
        } else {
            self.lost += 1;
        }
    }
    /// Also on a page that is full: what the launcher itself has to say. There is room for a few of these.
    pub fn add(&mut self, title: &str, mut body: Value) {
        let kind = KINDS.iter().find(|k| !body[**k].is_null()).unwrap_or(&"card");
        let before = self.cards.iter().filter(|c| !c[*kind].is_null()).count();
        body["id"] = format!("{}{kind}{before}", self.under).into();
        body["title"] = title.into();
        self.cards.push(body);
    }
    /// Columns take cards of their own. When there is no room for all of these, the texts have none, and only what doesn't fit then is left out. A line
    /// says so.
    fn whole(&mut self, lay: impl Fn(&mut View) -> Result<(), String>) -> Result<(), String> {
        let empty = self.clone();
        lay(self)?;
        if self.lost > 0 {
            *self = View { flat: true, ..empty };
            lay(self)?;
        }
        if self.lost > 0 {
            self.add("", json!({ "text": [dim(format!("… and {} more cards. A page has room for {CARDS}", self.lost))] }));
        }
        Ok(())
    }
    /// Text, with a card of its own for each table and all that must have columns in it.
    pub fn text(&mut self, title: &str, lines: Vec<Line>) {
        let parts = if self.flat { vec![] } else { super::log::parts(lines.clone()) };
        // A table has its head and its rows.
        let whole = |p: &(&str, Vec<Value>)| p.0 != "table" || fits(p.1[..1].iter().chain(items(&p.1[1])));
        if parts.is_empty() || parts.len() > PARTS || !parts.iter().all(whole) {
            return self.put(title, json!({ "text": pieces(lines) }));
        }
        let mut title = title;
        for (kind, mut args) in parts {
            let first = args.first_mut().map(Value::take).unwrap_or_default();
            match kind {
                "table" => self.put(title, json!({ "head": first, "table": args.get(1) })),
                "grid" => self.even(title, first),
                kind => self.put(title, json!({ kind: first })),
            }
            title = "";
        }
    }
    /// Pieces with letters of the same width. The window makes these as large as there is room for: as a terminal, they are no larger than other text.
    fn even(&mut self, title: &str, pieces: Value) {
        const COLUMNS: usize = 80;
        let mut all = items(&pieces).to_vec();
        // The launcher makes four spaces of a tab.
        let letters = |p: &Value| text(some(&p["text"]).unwrap_or(p)).chars().map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>();
        let long = |line: &[Value]| line.iter().map(letters).sum::<usize>();
        let lines: Vec<usize> = all.split(|p| p == "\n").map(long).collect();
        // The launcher takes no larger ones.
        if lines.len() > 100 || lines.iter().any(|n| *n > 300) {
            return self.put(title, json!({ "text": pieces }));
        }
        let end = all.iter().position(|p| p == "\n").unwrap_or(all.len());
        all.insert(end, " ".repeat(COLUMNS.saturating_sub(lines[0])).into());
        self.put(title, json!({ "grid": all }));
    }
    fn moves(&mut self, seconds: f64) {
        self.every = Some(self.every.map_or(seconds, |e| e.min(seconds)));
    }

    /// `page.show{ … }`
    pub fn page(&mut self, p: &Value, around: &Around) -> Result<(), String> {
        self.whole(|v| v.lay_page(p, around))
    }
    /// `widget.show{ … }`: a page with one card. `name`: of the plugin.
    pub fn widget(&mut self, w: &Value, kind: &str, name: &str, around: &Around) -> Result<(), String> {
        self.whole(|v| v.lay_widget(w, kind, name, around))
    }
    fn lay_page(&mut self, p: &Value, around: &Around) -> Result<(), String> {
        let cards = items(&p["cards"]);
        if cards.is_empty() {
            return Err("page: cards is needed: a list of 1 to 8 cards".into());
        }
        let (title, under) = (line(&p["title"]), line(&p["subtitle"]));
        // The window has one line for both, and the tabs. What doesn't fit there is read before the first card.
        if title.chars().count() + under.chars().count() <= TITLE && items(&p["views"]).is_empty() {
            self.title = joined([title, under], " · ");
        } else {
            self.title = title;
            if !under.is_empty() {
                self.put("", json!({ "text": [dim(under)] }));
            }
        }
        for (i, c) in cards.iter().enumerate() {
            let kind = c["kind"].as_str().ok_or_else(|| format!("page: card {}: kind is needed: stat, text, list …", i + 1))?;
            self.card(kind, c, "", around).map_err(|e| format!("page: card {}: {e}", i + 1))?;
        }
        for v in items(&p["views"]) {
            let Some(a) = action(v) else { continue };
            if v["on"] == true {
                self.tab = self.tabs.len();
            }
            self.tabs.push(a.label.clone());
            self.views.push(a);
        }
        for (name, before, after) in [("previous", "‹ ", ""), ("next", "", " ›")] {
            if let Some(mut a) = action(&p[name]) {
                a.label = format!("{before}{}{after}", a.label);
                self.button_as(Some(name), a, "normal");
            }
        }
        items(&p["buttons"]).iter().enumerate().filter_map(|(i, b)| Some((i, action(b)?))).for_each(|(i, a)| {
            self.button(a, if i == 0 { "accent" } else { "normal" });
        });
        if let Some(a) = action(&p["refresh"]) {
            self.button(Action { label: "Refresh".into(), ..a }, "normal");
        }
        Ok(())
    }

    fn lay_widget(&mut self, w: &Value, kind: &str, name: &str, around: &Around) -> Result<(), String> {
        let title = line(&w["title"]);
        self.title = if title.is_empty() { name.into() } else { title };
        self.card(w["kind"].as_str().unwrap_or(kind), w, &self.title.clone(), around)?;
        if let Some(seconds) = number(&w["refresh"]) {
            self.moves(seconds.clamp(10.0, 3600.0));
        }
        self.button(Action { what: What::Run(String::new()), label: "Refresh".into(), form: None, danger: false, above: false }, "normal");
        Ok(())
    }

    /// `known`: a title that the page has already.
    fn card(&mut self, kind: &str, c: &Value, known: &str, around: &Around) -> Result<(), String> {
        let title = line(&c["title"]);
        let badge = line(&c["badge"]);
        let title = if title == known { String::new() } else { title };
        let title = match (title.is_empty(), badge.is_empty()) {
            (_, true) => title,
            (true, false) => badge,
            _ => format!("{title} ({badge})"),
        };
        match kind {
            "stat" => self.stat(&title, c),
            "text" => {
                let mut all = marks::lines(&text(&c["text"]));
                let caption = line(&c["caption"]);
                if !caption.is_empty() {
                    all.push(Line::Text(vec![Piece::new(caption, "dim", false)]));
                }
                self.text(&title, all);
            }
            "list" => self.list(&title, c),
            "progress" => self.progress(&title, c),
            "chart" => self.chart(&title, c, around.now),
            "countdown" => self.countdown(&title, c, around.now),
            "buttons" | "toggles" | "choice" => self.choices(&title, c),
            "counter" => self.counter(&title, c),
            "clock" => self.clocks(&title, c, around)?,
            "agenda" => self.agenda(&title, c, around.now),
            "image" => {
                // The launcher gets it, only from a website of `@connects`.
                let (address, caption) = (text(&c["image"]), line(&c["caption"]));
                if !address.starts_with("https://") {
                    return Err("image must be an https address".into());
                }
                self.put(&title, json!({ "image": address }));
                if !caption.is_empty() {
                    self.put("", json!({ "text": caption, "tone": "dim" }));
                }
            }
            "versus" => self.versus(&title, c),
            "sky" => self.sky(&title, c, around.now),
            "tiles" => {
                let row = |i: &Value| {
                    let arrow = match i["trend"].as_str() {
                        Some("up") => " ↑",
                        Some("down") => " ↓",
                        _ => "",
                    };
                    let value = joined([line(&i["value"]), line(&i["unit"])], " ");
                    (
                        vec![json!({ "title": with_icon(&i["icon"], line(&i["label"])), "note": format!("{value}{arrow}") })],
                        action(&i["tap"]),
                    )
                };
                self.rows(&title, items(&c["items"]).iter().map(row).collect(), "");
            }
            "columns" => {
                let all = items(&c["items"]);
                let level: Vec<Value> = all.iter().map(|i| number(&i["level"]).into()).collect();
                if level.iter().any(|l| !l.is_null()) {
                    let labels: Vec<String> = all.iter().map(|i| line(&i["top"])).collect();
                    self.put(&title, json!({ "chart": "bars", "series": level, "labels": labels }));
                }
                let row = |i: &Value| {
                    let now = if i["now"] == true { "now" } else { "" };
                    let icon = with_icon(&i["icon"], String::new());
                    vec![line(&i["top"]), joined([icon.trim().into(), line(&i["value"])], " "), line(&i["detail"]), now.into()]
                };
                self.table_of(
                    if self.cards.last().is_some_and(|c| c["title"] == title) { "" } else { &title },
                    vec![],
                    all.iter().map(row).collect(),
                );
            }
            "table" => {
                let mut rows: Vec<Vec<String>> =
                    items(&c["rows"]).iter().take(ROWS).map(|r| cells(r, 8).iter().map(line).collect()).collect();
                let head = if c["header"] == true && !rows.is_empty() { rows.remove(0) } else { vec![] };
                self.table_of(&title, head, rows);
            }
            "code" => {
                let value = vec![Piece::new(text(&c["value"]), "", false), Piece::new(format!("\n{}", line(&c["label"])), "dim", false)];
                self.put(&title, json!({ "text": pieces(vec![Line::Text(value)]) }));
            }
            "terminal" => {
                let all = items(&c["lines"]);
                let mut lines: Vec<Line> =
                    all[all.len().saturating_sub(POINTS)..].iter().flat_map(|l| marks::lines(&text(l))).take(100).collect();
                if c["running"] == true && lines.len() < 100 {
                    lines.push(Line::Text(vec![Piece::new("▌", "accent", false)]));
                }
                let cut = |l: Line| {
                    Line::Text(vec![Piece::new(
                        match l {
                            Line::Text(p) | Line::Even(p) => {
                                p.iter().map(|p| p.text.as_str()).collect::<String>().chars().take(200).collect::<String>()
                            }
                            Line::Row { .. } | Line::Bar(_) => String::new(),
                        },
                        "",
                        false,
                    )])
                };
                self.put(&title, json!({ "grid": pieces(lines.into_iter().map(cut).collect()) }));
            }
            "share" => self.share(&title, c),
            "trip" => self.trip(&title, c, around.now),
            "deck" => {
                let mut rows = vec![];
                for (i, card) in items(&c["items"]).iter().enumerate() {
                    let key = format!("{title}/{i}/{}", line(&card["title"]));
                    let (back, button) = (line(&card["back"]), action(&card["button"]["tap"]));
                    let turned = around.turned.contains(&key);
                    let under = if turned { back.clone() } else { line(&card["text"]) };
                    let turn = (!back.is_empty()).then(|| Action {
                        what: What::Turn(key),
                        label: String::new(),
                        form: None,
                        danger: false,
                        above: false,
                    });
                    let note = if back.is_empty() || turned { "" } else { "Turn" };
                    let mut row = json!({ "title": with_icon(&card["icon"], line(&card["title"])), "subtitle": under, "note": note });
                    if let (Some(b), Some(_)) = (&button, &turn) {
                        let id = self.act(&said(&row), b.clone());
                        row["buttons"] = json!([{ "id": id, "label": b.label }]);
                    }
                    rows.push((vec![row], turn.or(button)));
                }
                self.rows(&title, rows, "");
            }
            "shader" => {
                let words = [(&c["value"], true), (&c["label"], false), (&c["caption"], false), (&c["alt"], false)];
                let l = words.iter().map(|(v, bold)| (line(v), *bold)).filter(|w| !w.0.is_empty());
                let one = |(text, bold)| Line::Text(vec![Piece::new(text, if bold { "" } else { "dim" }, bold)]);
                self.put(&title, json!({ "text": pieces(l.map(one).collect()) }));
            }
            "web" => {
                let words = vec![dim("This part is a web page of the plugin, which only Kolahal can show: "), line(&c["alt"]).into()];
                self.put(&title, json!({ "text": words }));
            }
            other => return Err(format!("there is no card '{}'", other.chars().take(24).collect::<String>())),
        }
        self.around(c);
        Ok(())
    }

    /// What every card can have.
    fn around(&mut self, c: &Value) {
        let small = joined([line(&c["note"]), line(&c["footer"])], " · ");
        if !small.is_empty() {
            self.put("", json!({ "text": [dim(small)] }));
        }
        let own = c["tap"].is_object() && c["kind"] != "counter";
        for a in [own.then(|| &c["tap"]), Some(&c["button"]["tap"])].into_iter().flatten().chain(items(&c["menu"])) {
            if let Some(a) = action(a) {
                self.button(a, "normal");
            }
        }
        self.below();
    }

    /// The id of a row that says this. Without anything to do its place is enough.
    fn tap(&mut self, said: &str, v: &Value, place: usize) -> Value {
        action(v).map_or_else(|| format!("-{place}"), |a| self.act(said, a)).into()
    }
    /// What Enter on this row does, and its buttons. `v` is how the plugin describes it.
    fn does(&mut self, row: &mut Value, v: &Value, place: usize) {
        let (said, menu) = (said(row), items(&v["menu"]).iter().filter_map(action).take(8).collect::<Vec<_>>());
        row["id"] = match action(&v["tap"]) {
            Some(a) => self.act(&said, a),
            // Only its buttons do something. They say which one it is.
            None if !menu.is_empty() => self.free(row_name(&said, &format!("only {menu:?}"))),
            None => format!("-{place}"),
        }
        .into();
        let button = |a: Action| {
            let (label, tone) = (a.label.clone(), if a.danger { "error" } else { "normal" });
            json!({ "id": self.act(&said, a), "label": label, "tone": tone })
        };
        row["buttons"] = menu.into_iter().map(button).collect();
    }

    /// A list of rows with what Enter does.
    fn rows(&mut self, title: &str, rows: Vec<(Vec<Value>, Option<Action>)>, empty: &str) {
        let mut all = vec![];
        for (row, act) in rows {
            let id = act.map(|a| self.act(&row.iter().map(said).collect::<String>(), a));
            for mut r in row {
                r["id"] = id.clone().unwrap_or_else(|| format!("-{}", all.len())).into();
                all.push(r);
            }
        }
        self.put(title, json!({ "list": all, "empty": empty }));
    }
    fn table_of(&mut self, title: &str, head: Vec<String>, mut rows: Vec<Vec<String>>) {
        // No column that is empty everywhere.
        let wide = rows.iter().map(Vec::len).max().unwrap_or(0).max(head.len());
        let full: Vec<bool> = (0..wide)
            .map(|i| head.get(i).or(None).is_some_and(|h| !h.is_empty()) || rows.iter().any(|r| r.get(i).is_some_and(|c| !c.is_empty())))
            .collect();
        rows.iter_mut().for_each(|r| {
            let mut i = 0;
            r.retain(|_| {
                i += 1;
                full[i - 1]
            });
        });
        let head: Vec<String> = head.into_iter().zip(&full).filter(|(_, f)| **f).map(|(h, _)| h).collect();
        self.put(title, json!({ "table": rows, "head": head }));
    }

    fn stat(&mut self, title: &str, c: &Value) {
        let arrow = match c["trend"].as_str() {
            Some("up") => "↑ ",
            Some("down") => "↓ ",
            _ => "",
        };
        let delta = line(&c["delta"]);
        let target = line(&c["target"]);
        let label = joined(
            [
                line(&c["label"]),
                if target.is_empty() { target } else { format!("of {target}") },
                if delta.is_empty() { arrow.trim().into() } else { format!("{arrow}{delta}") },
            ],
            " · ",
        );
        let value = with_icon(&c["icon"], joined([line(&c["value"]), line(&c["unit"])], " "));
        self.put(title, json!({ "stat": value, "label": label, "tone": tone(&c["color"]) }));
        if let Some(p) = number(&c["progress"]) {
            self.put("", json!({ "progress": p, "label": percent(p) }));
        }
        let more: Vec<(String, String)> = items(&c["more"]).iter().map(|m| (line(&m["value"]), line(&m["label"]))).collect();
        if !more.is_empty() {
            self.put("", json!({ "text": pieces(marks::lines(&marks::stats(&more))) }));
        }
        let points = points(&c["points"]);
        if points.len() > 1 {
            self.put("", json!({ "chart": "line", "series": points }));
        }
    }

    fn list(&mut self, title: &str, c: &Value) {
        let lead = &c["lead"];
        let mut title = title;
        if lead.is_object() {
            self.put(title, json!({ "stat": joined([line(&lead["value"]), line(&lead["unit"])], " "), "label": line(&lead["label"]) }));
            title = "";
        }
        let mut rows = vec![];
        for (i, r) in items(&c["items"]).iter().take(ROWS).enumerate() {
            let range = &r["range"];
            let note = line(&r["trailing"]);
            let note = match (note.is_empty(), number(&range["low"]), number(&range["high"])) {
                (true, Some(low), Some(high)) => format!("{low} to {high}"),
                _ => note,
            };
            let title = with_icon(&r["icon"], line(&r["title"]));
            let mut row = json!({ "title": title, "subtitle": line(&r["detail"]), "note": note });
            self.does(&mut row, r, i);
            if let Some(done) = r["done"].as_bool() {
                row["check"] = done.into();
            }
            rows.push(row);
        }
        let search = rows.len() > 15;
        let empty = joined([line(&c["empty"]), line(&c["emptyDetail"])], ". ");
        self.put(title, json!({ "list": rows, "empty": empty, "search": search }));
    }

    fn progress(&mut self, title: &str, c: &Value) {
        let stages = items(&c["stages"]);
        if !stages.is_empty() {
            let at = number(&c["stage"]).unwrap_or(1.0) as usize;
            let details = items(&c["details"]);
            let mut lines = vec![];
            for (i, s) in stages.iter().enumerate() {
                let (sign, tone) = if i + 1 < at {
                    ("✓ ", "good")
                } else if i + 1 == at {
                    ("● ", "accent")
                } else {
                    ("○ ", "dim")
                };
                let mut l = vec![Piece::new(sign, tone, false), Piece::new(line(s), "", i + 1 == at)];
                let more = joined(
                    [details.get(i).map(line).unwrap_or_default(), if i + 1 == at { line(&c["label"]) } else { String::new() }],
                    " · ",
                );
                if !more.is_empty() {
                    l.push(Piece::new(format!("  {more}"), "dim", false));
                }
                lines.push(Line::Text(l));
            }
            return self.put(title, json!({ "text": pieces(lines) }));
        }
        let all = items(&c["items"]);
        if !all.is_empty() {
            let largest = all.iter().filter_map(|i| number(&i["value"])).fold(0.0, f64::max);
            let top = number(&c["max"]).unwrap_or(largest);
            for (i, bar) in all.iter().enumerate() {
                let (value, max) = (number(&bar["value"]).unwrap_or(0.0), number(&bar["max"]).unwrap_or(top));
                let share = if max > 0.0 { value / max } else { 0.0 };
                let said = line(&bar["text"]);
                let label = joined([line(&bar["label"]), if said.is_empty() { percent(share) } else { said }, line(&bar["unit"])], " · ");
                self.put(if i == 0 { title } else { "" }, json!({ "progress": share, "label": label }));
            }
            return;
        }
        let (min, max) = (number(&c["min"]).unwrap_or(0.0), number(&c["max"]).unwrap_or(1.0));
        let value = number(&c["value"]).unwrap_or(min);
        let share = if max > min { (value - min) / (max - min) } else { 0.0 };
        let said = line(&c["text"]);
        let said = if said.is_empty() && c["style"] == "gauge" {
            shown(value)
        } else if said.is_empty() {
            percent(share)
        } else {
            said
        };
        self.put(title, json!({ "progress": share, "label": joined([joined([said, line(&c["unit"])], " "), line(&c["label"])], " · ") }));
    }

    fn chart(&mut self, title: &str, c: &Value, now: i64) {
        let (value, label) = (line(&c["value"]), line(&c["label"]));
        let mut title = if title.is_empty() && value.is_empty() { label.clone() } else { title.to_string() };
        if !value.is_empty() {
            self.put(&title, json!({ "stat": value, "label": label }));
            title.clear();
        }
        let style = c["style"].as_str().unwrap_or("line");
        let given = items(&c["points"]);
        let several = items(&c["series"]);
        let longest = several.iter().map(|s| items(&s["points"]).len()).max().unwrap_or(given.len());
        let first = longest.saturating_sub(POINTS);
        if longest < if style == "dots" { 1 } else { 2 } && c["empty"].is_string() {
            return self.put(&title, json!({ "text": [dim(line(&c["empty"]))] }));
        }
        let p = points(&c["points"]);
        let zones = items(&c["zones"]);
        if style == "dots" && (!zones.is_empty() || p.iter().all(|p| p.as_f64().is_none_or(|p| p == 0.0 || p == 1.0))) {
            let last = c["last"].as_str().and_then(clock::parse_day).unwrap_or(now);
            return self.put(&title, json!({ "grid": pieces(calendar(&p, zones, last)) }));
        }
        let mut labels: Vec<String> = items(&c["labels"]).iter().map(line).collect();
        let shown_points = longest - first;
        if labels.len() == 2 && shown_points > 2 {
            // Only words for the two ends.
            let end = labels.pop().unwrap_or_default();
            labels.resize(shown_points - 1, String::new());
            labels.push(end);
        } else {
            labels.drain(..first.min(labels.len()));
        }
        let mut series: Vec<Value> = several.iter().map(|s| json!({ "name": line(&s["label"]), "values": points(&s["points"]) })).collect();
        if series.is_empty() {
            series.push(json!({ "name": "", "values": p }));
        }
        let mut under = vec![];
        if let Some(goal) = number(&c["goal"]["value"]) {
            let name = line(&c["goal"]["label"]);
            let name = if name.is_empty() { "Goal".into() } else { name };
            if style == "line" {
                series.push(json!({ "name": name, "values": vec![goal; shown_points] }));
            } else {
                under.push(format!("{name}: {}", shown(goal)));
            }
        }
        for m in items(&c["marks"]) {
            let Some(at) = number(&m["at"]).map(|n| n as usize).filter(|n| *n > first) else { continue };
            let name = labels.get(at - 1 - first).filter(|l| !l.is_empty()).cloned().unwrap_or_else(|| format!("Point {}", at - first));
            under.push(format!("{name}: {}", line(&m["label"])));
        }
        self.put(&title, json!({ "chart": if style == "line" { "line" } else { "bars" }, "series": series, "labels": labels }));
        if !under.is_empty() {
            self.put("", json!({ "text": [dim(under.join(" · "))] }));
        }
    }

    fn countdown(&mut self, title: &str, c: &Value, now: i64) {
        let days = |n: i64| if n == 1 { "1 day".into() } else { format!("{n} days") };
        let style = c["style"].as_str().unwrap_or_default();
        let mut seconds = 60.0;
        let value = if let Some(since) = time(&c["since"]) {
            let gone = (now - since as i64).max(0);
            if style == "clock" {
                seconds = 1.0;
                clock::running(gone)
            } else {
                days(gone / 86400)
            }
        } else {
            let to = time(&c["to"]).unwrap_or(now as f64) as i64;
            let (left, apart) = (to - now, clock::days_between(now, to));
            let running = style == "clock" || style.is_empty() && left <= 48 * 3600;
            let reached = line(&c["reached"]);
            match (left > 0, apart) {
                (true, _) if running => {
                    seconds = 1.0;
                    clock::running(left)
                }
                (true, 0) => "Today".into(),
                (true, n) => days(n),
                (false, 0) => {
                    if reached.is_empty() {
                        "Today".into()
                    } else {
                        reached
                    }
                }
                (false, n) => format!("{} ago", days(-n)),
            }
        };
        self.moves(seconds);
        self.put(title, json!({ "stat": value, "label": line(&c["label"]), "tone": tone(&c["color"]) }));
        if let (Some(from), Some(to)) = (time(&c["from"]), time(&c["to"]))
            && to > from
        {
            let label = format!("{} – {}", clock::day_name(from as i64, now), clock::day_name(to as i64, now));
            self.put("", json!({ "progress": (now as f64 - from) / (to - from), "label": label }));
        }
    }

    fn choices(&mut self, title: &str, c: &Value) {
        let selected = number(&c["selected"]).map(|n| n as usize);
        let mut rows = vec![];
        for (i, b) in items(&c["items"]).iter().enumerate() {
            let chosen = if selected == Some(i + 1) { "chosen" } else { "" };
            let note = joined([line(&b["value"]), chosen.into()], " · ");
            let mut row = json!({ "title": with_icon(&b["icon"], line(&b["label"])), "note": note });
            row["id"] = self.tap(&said(&row), &b["tap"], i);
            if let Some(on) = b["on"].as_bool() {
                row["check"] = on.into();
            }
            rows.push(row);
        }
        self.put(title, json!({ "list": rows }));
    }

    fn counter(&mut self, title: &str, c: &Value) {
        let (value, step) = (number(&c["value"]).unwrap_or(0.0), number(&c["step"]).unwrap_or(1.0));
        let goal = number(&c["goal"]);
        let unit = line(&c["unit"]);
        let of = goal.map(|g| format!("of {}", shown(g))).unwrap_or_default();
        let label = joined([line(&c["label"]), of], " · ");
        self.put(title, json!({ "stat": joined([shown(value), unit], " "), "label": label, "tone": tone(&c["color"]) }));
        if let Some(g) = goal.filter(|g| *g > 0.0) {
            self.put("", json!({ "progress": value / g, "label": percent(value / g) }));
        }
        // The plugin gets its words and the new number.
        let Some(Action { what: What::Run(args), .. }) = action(&c["tap"]) else { return };
        for (sign, to) in [("−", value - step), ("+", value + step)] {
            if number(&c["min"]).is_some_and(|m| to < m) || number(&c["max"]).is_some_and(|m| to > m) {
                continue;
            }
            let args = joined([args.clone(), shown(to)], " ");
            let label = format!("{sign} {}", shown(step));
            self.button(Action { what: What::Run(args), label, form: None, danger: false, above: false }, "accent");
        }
    }

    fn clocks(&mut self, title: &str, c: &Value, around: &Around) -> Result<(), String> {
        let here = clock::local(around.now, false).map_or(0, |t| t.tm_gmtoff / 60);
        let today = clock::iso(around.now);
        let mut rows = vec![];
        for z in items(&c["zones"]).iter().take(20) {
            let zone = z["zone"].as_str().ok_or("each of zones needs a zone")?;
            let t = (around.zone)(zone)?;
            let part = |name: &str| t[name].as_i64().unwrap_or_default();
            let time = format!("{:02}:{:02}", part("hour"), part("minute"));
            let time = if c["seconds"] == true { format!("{time}:{:02}", part("second")) } else { time };
            let day = format!("{:04}-{:02}-{:02}", part("year"), part("month"), part("day"));
            // As if both were in the same zone: the difference is what a clock here would show.
            let there = clock::parse_day(&day).unwrap_or(around.now) / 60 + part("hour") * 60 + part("minute");
            let mine = clock::parse_day(&today).unwrap_or(around.now) / 60 + (around.now + here * 60).rem_euclid(86400) / 60;
            let apart = there - mine;
            let said = match apart {
                0 => "Same time".to_string(),
                n => format!("{} {}", clock::duration(n.abs() * 60), if n > 0 { "ahead" } else { "behind" }),
            };
            let day = match day.cmp(&today) {
                std::cmp::Ordering::Less => "Yesterday",
                std::cmp::Ordering::Equal => "",
                std::cmp::Ordering::Greater => "Tomorrow",
            };
            let label = line(&z["label"]);
            let label = if label.is_empty() { zone.rsplit('/').next().unwrap_or(zone).replace('_', " ") } else { label };
            rows.push((vec![json!({ "title": label, "subtitle": joined([said, day.into()], " · "), "note": time })], None));
        }
        self.moves(if c["seconds"] == true { 1.0 } else { 20.0 });
        self.rows(title, rows, "");
        Ok(())
    }

    fn agenda(&mut self, title: &str, c: &Value, now: i64) {
        let days = number(&c["days"]).unwrap_or(3.0).clamp(1.0, 14.0) as i64;
        let mut events: Vec<(i64, bool, i64, &Value)> = vec![];
        for e in items(&c["events"]) {
            let Some(starts) = time(&e["starts"]).map(|n| n as i64) else { continue };
            let ends = time(&e["ends"]).map(|n| n as i64);
            let day = clock::days_between(now, starts).max(0);
            let over = ends.map_or(clock::days_between(now, starts) < 0, |e| e <= now);
            if !over && day < days {
                events.push((day, e["allDay"] != true, starts, e));
            }
        }
        events.sort_by_key(|e| (e.0, e.1, e.2));
        if events.is_empty() {
            let empty = line(&c["empty"]);
            return self.put(title, json!({ "list": [], "empty": if empty.is_empty() { "Nothing planned".into() } else { empty } }));
        }
        let mut day = -1;
        let mut rows: Vec<Value> = vec![];
        let mut heading = String::new();
        for (d, timed, starts, e) in events {
            if d != day {
                if !rows.is_empty() {
                    self.put(&heading, json!({ "list": std::mem::take(&mut rows) }));
                }
                (day, heading) = (d, clock::day_name(starts.max(now), now));
            }
            let time = match (timed, time(&e["ends"])) {
                (false, _) => "all day".into(),
                (_, Some(end)) if starts <= now => format!("now, until {}", clock::clock(end as i64)),
                (_, Some(end)) => format!("{} – {}", clock::clock(starts), clock::clock(end as i64)),
                _ => clock::clock(starts),
            };
            let mut row = json!({ "title": line(&e["title"]), "subtitle": line(&e["where"]), "note": time });
            self.does(&mut row, e, rows.len());
            rows.push(row);
        }
        self.put(&heading, json!({ "list": rows }));
    }

    fn versus(&mut self, title: &str, c: &Value) {
        let sides = items(&c["sides"]);
        let score = line(&c["score"]);
        let halves = ["–", " · ", ":", "-"].iter().find_map(|s| score.split_once(s)).filter(|h| !h.1.contains(['–', ':']));
        let turn = number(&c["turn"]).map(|n| n as usize);
        let rows = sides.iter().enumerate().map(|(i, s)| {
            let own = line(&s["score"]);
            let half = halves.map(|h| if i == 0 { h.0 } else { h.1 }).unwrap_or_default().trim().to_string();
            let left = time(&s["clock"]).map(|n| clock::running(n as i64)).unwrap_or_default();
            let sign = if turn == Some(i + 1) { "● " } else { "" };
            let more = joined(items(&s["lines"]).iter().map(line), " · ");
            vec![
                format!("{sign}{}", line(&s["name"])),
                if own.is_empty() { half } else { own },
                joined([left, line(&s["text"])], " · "),
                joined([line(&s["detail"]), more], " · "),
            ]
        });
        self.table_of(title, vec![], rows.collect());
        if !score.is_empty() && halves.is_none() {
            self.put("", json!({ "text": [{ "text": score, "bold": true }] }));
        }
        let values: Vec<f64> = sides.iter().filter_map(|s| number(&s["value"])).collect();
        if let [a, b] = values[..]
            && a + b > 0.0
        {
            self.put("", json!({ "progress": a / (a + b), "label": format!("{} – {}", percent(a / (a + b)), percent(b / (a + b))) }));
        }
        let caption = line(&c["caption"]);
        if !caption.is_empty() {
            self.put("", json!({ "text": [dim(caption)] }));
        }
    }

    fn sky(&mut self, title: &str, c: &Value, now: i64) {
        let moon = number(&c["phase"]);
        let day = if moon.is_some() { 89400 } else { 86400 };
        let when = |v: &Value| time(v).map_or(now, |n| n as i64);
        let (rises, sets) = (when(&c["rises"]), when(&c["sets"]));
        // Times of an earlier day still work.
        let next = |t: i64| if t > now { t } else { t + (now - t) / day * day + day };
        let (up, down) = (next(rises), next(sets));
        let name = if moon.is_some() { ("Moonrise", "Moonset") } else { ("Sunrise", "Sunset") };
        let (what, at) = if up < down { (name.0, up) } else { (name.1, down) };
        let next_one = format!("{what} in {}", clock::duration(at - now));
        match moon {
            Some(p) => self.put(title, json!({ "stat": percent(p), "label": phase(p, c["waxing"] == true) })),
            None => self.put(title, json!({ "stat": clock::clock(at), "label": next_one.clone() })),
        }
        self.moves(60.0);
        self.put("", json!({ "text": [dim(format!("{} {}  {} {}", name.0, clock::clock(rises), name.1, clock::clock(sets)))] }));
        let row = |p: &Value| {
            let said = phase(number(&p["phase"]).unwrap_or(0.0), p["waxing"] == true);
            vec![said.into(), clock::day_name(when(&p["at"]), now)]
        };
        let phases: Vec<Vec<String>> = items(&c["phases"]).iter().filter(|p| when(&p["at"]) > now).map(row).collect();
        if !phases.is_empty() {
            self.table_of("", vec![], phases);
        }
    }

    fn share(&mut self, title: &str, c: &Value) {
        let mut title = title;
        let value = joined([line(&c["value"]), line(&c["unit"])], " ");
        if !value.is_empty() || c["label"].is_string() {
            self.put(title, json!({ "stat": value, "label": line(&c["label"]) }));
            title = "";
        }
        let parts = items(&c["items"]);
        let all: f64 = parts.iter().filter_map(|p| number(&p["value"])).sum();
        let bar = |p: &Value| {
            let share = number(&p["value"]).unwrap_or(0.0) / if all > 0.0 { all } else { 1.0 };
            marks::meter(
                0.0,
                share,
                p["color"].as_str().unwrap_or("accent"),
                &line(&p["label"]),
                &joined([line(&p["text"]), percent(share)], "  "),
            )
        };
        self.text(title, marks::lines(&parts.iter().map(bar).collect::<Vec<_>>().join("\n")));
    }

    fn trip(&mut self, title: &str, c: &Value, now: i64) {
        let (from, to) = (&c["from"], &c["to"]);
        let place = |p: &Value| joined([line(&p["code"]), line(&p["name"])], " ");
        let times = (time(&from["at"]), time(&to["at"]));
        let by_clock = match times {
            (Some(a), Some(b)) if b > a => Some(((now as f64 - a) / (b - a)).clamp(0.0, 1.0)),
            _ => None,
        };
        let left = line(&c["left"]);
        let left = match times {
            _ if !left.is_empty() => left,
            (Some(a), _) if (now as f64) < a => format!("Leaves in {}", clock::duration(a as i64 - now)),
            (_, Some(b)) if (now as f64) < b => format!("{} left", clock::duration(b as i64 - now)),
            (_, Some(_)) => "Arrived".into(),
            _ => String::new(),
        };
        let at = |v: Option<f64>| v.map(|t| clock::clock(t as i64)).unwrap_or_default();
        let label = joined([left, line(&c["status"])], " · ");
        self.put(title, json!({ "stat": format!("{} → {}", place(from), place(to)), "label": label, "tone": tone(&c["statusColor"]) }));
        if let Some(p) = number(&c["progress"]).or(by_clock) {
            self.moves(30.0);
            self.put("", json!({ "progress": p, "label": joined([at(times.0), at(times.1)], " – ") }));
        }
        let facts = items(&c["facts"]).iter().map(|f| vec![line(&f["label"]), line(&f["value"])]).collect::<Vec<_>>();
        if !facts.is_empty() {
            self.table_of("", vec![], facts);
        }
    }

    /// Buttons as rows of the log, which has none. A link is no use there without the page around it.
    pub fn presses(&self, buttons: &[Value]) -> Vec<Value> {
        let one = |b: &Value| {
            let id = b["id"].as_str()?;
            let a = self.action(id).filter(|a| matches!(a.what, What::Run(_)) && a.label != "Refresh")?;
            Some(super::log::act(a, json!({ "id": id, "title": a.label })))
        };
        buttons.iter().filter_map(one).collect()
    }

    /// The same as blocks for the log: `page.log`. Each is the name of an `out` function and its arguments.
    pub fn blocks(&self) -> Vec<(&'static str, Vec<Value>)> {
        let mut all = vec![("text", vec![json!([{ "text": self.title, "bold": true }])])];
        for c in &self.cards {
            let title = c["title"].as_str().unwrap_or_default();
            if !title.is_empty() {
                all.push(("text", vec![json!([{ "text": title, "bold": true }])]));
            }
            if c["list"].is_array() {
                let mut rows = vec![];
                for r in items(&c["list"]) {
                    let check = r["check"].as_bool().map(|c| if c { "✓" } else { "○" }.to_string()).unwrap_or_default();
                    rows.push(vec![check, line(&r["title"]), line(&r["note"]), line(&r["subtitle"])]);
                }
                if rows.is_empty() {
                    all.push(("text", vec![c["empty"].clone(), "dim".into()]));
                    continue;
                }
                let none = rows.iter().all(|r| r[0].is_empty());
                rows.iter_mut().filter(|_| none).for_each(|r| drop(r.remove(0)));
                all.push(("table", vec![json!([]), json!(rows)]));
            } else if c["buttons"].is_array() {
                let rows = self.presses(items(&c["buttons"]));
                all.extend((!rows.is_empty()).then(|| ("list", vec![rows.into()])));
            } else if c["table"].is_array() {
                all.push(("table", vec![c["head"].clone(), c["table"].clone()]));
            } else if !c["progress"].is_null() {
                all.push(("progress", vec![c["progress"].clone(), c["label"].clone()]));
            } else if !c["image"].is_null() {
                all.push(("text", vec![json!([{ "text": c["image"], "tone": "dim" }])]));
            } else if !c["stat"].is_null() {
                all.push(("text", vec![json!([{ "text": c["stat"], "bold": true }, format!("  {}", line(&c["label"]))])]));
            } else if let Some(series) = c["series"].as_array() {
                let (labels, mut bars) = (items(&c["labels"]), vec![]);
                for s in series.iter().filter(|_| series[0].is_object()) {
                    let values: Vec<f64> = items(&s["values"]).iter().map(|v| v.as_f64().unwrap_or(0.0)).collect();
                    let top = values.iter().copied().fold(0.0, f64::max);
                    for (i, v) in values.iter().enumerate() {
                        let label = labels.get(i).map(line).filter(|l| !l.is_empty()).unwrap_or_else(|| (i + 1).to_string());
                        bars.push(marks::meter(0.0, if top > 0.0 { v / top } else { 0.0 }, "accent", &label, &shown(*v)));
                    }
                }
                all.extend(super::log::parts(marks::lines(&marks::more(bars.clone(), bars.len()))));
            } else {
                let body = [&c["text"], &c["grid"], &c["code"]].into_iter().find(|v| !v.is_null()).cloned();
                all.extend(body.map(|b| ("text", vec![b])));
            }
        }
        all
    }
}

fn percent(share: f64) -> String {
    format!("{:.0}%", if share.is_finite() { share * 100.0 } else { 0.0 })
}
/// A number without digits that nobody wants: 8 and not 8.0, 0.3 and not 0.30000000000000004.
pub fn shown(n: f64) -> String {
    let n = (n * 1e6).round() / 1e6;
    if n == 0.0 { "0".into() } else { n.to_string() }
}
/// The newest ones. What is no number is a gap.
fn points(v: &Value) -> Vec<Value> {
    let all = items(v);
    all[all.len().saturating_sub(POINTS)..].iter().map(|p| number(p).into()).collect()
}
fn phase(lit: f64, waxing: bool) -> &'static str {
    match (lit, waxing) {
        (l, _) if l < 0.03 => "New moon",
        (l, _) if l > 0.97 => "Full moon",
        (l, true) if l < 0.45 => "Waxing crescent",
        (l, true) if l <= 0.55 => "First quarter",
        (_, true) => "Waxing gibbous",
        (l, false) if l < 0.45 => "Waning crescent",
        (l, false) if l <= 0.55 => "Last quarter",
        _ => "Waning gibbous",
    }
}

/// A dot for each day, a line for each week, from Monday on. The last point is the day `last`.
fn calendar(points: &[Value], zones: &[Value], last: i64) -> Vec<Line> {
    let Some(t) = clock::local(last, false) else { return vec![] };
    let day = |back: i32| clock::day(t.tm_year.saturating_add(1900), t.tm_mon + 1, t.tm_mday - back);
    let weekday = |at: i64| clock::local(at, false).map_or(0, |t| (t.tm_wday as usize + 6) % 7);
    let mut lines = vec![Line::Text(vec![Piece::new("       Mo Tu We Th Fr Sa Su", "dim", false)])];
    let mut row: Vec<Piece> = vec![];
    for (i, p) in points.iter().enumerate() {
        let at = day((points.len() - 1 - i) as i32);
        let place = weekday(at);
        if row.is_empty() || place == 0 {
            if !row.is_empty() {
                lines.push(Line::Text(std::mem::take(&mut row)));
            }
            let name = clock::date("%d %b", at).ok().and_then(|d| d.as_str().map(String::from)).unwrap_or_default();
            row.push(Piece::new(format!("{name:<7}{}", "   ".repeat(place)), "dim", false));
        }
        let value = p.as_f64();
        let zone = value.and_then(|v| zones.iter().rev().find(|z| number(&z["from"]).is_some_and(|f| f <= v)));
        let color = zone.map_or("accent", |z| tone(&z["color"]));
        row.push(match value {
            Some(v) if v != 0.0 => Piece::new(" ● ", color, false),
            Some(_) => Piece::new(" ○ ", "dim", false),
            None => Piece::new(" · ", "dim", false),
        });
    }
    if !row.is_empty() {
        lines.push(Line::Text(row));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;
    fn view(page: Value) -> View {
        let mut v = View::default();
        let zone = |_: &str| Err("unknown".into());
        v.page(&page, &Around { now: NOW, turned: &BTreeSet::new(), zone: &zone }).unwrap();
        v
    }
    fn card(c: Value) -> View {
        view(json!({ "title": "T", "cards": [c] }))
    }

    /// The window cuts off what has no room in its column.
    #[test]
    fn a_table_with_room_for_all_of_it() {
        let whole = |rows: &[&[&str]]| fits(rows.iter().map(|r| json!(r)).collect::<Vec<_>>().iter());
        let (long, chinese) = ("x".repeat(60), "\u{6f22}".repeat(60));
        assert!(whole(&[&[&long, "10 of 12"], &["Tea", "2"]]));
        assert!(!whole(&[&[&chinese, "10 of 12"], &["Tea", "2"]]));
        assert!(whole(&[&[&chinese[..60], "2"]]), "20 letters");
        // The other column gets more of the room than it needs.
        assert!(!whole(&[&[&chinese[..60], &long[..35]]]));
        // The window looks at the first rows for how wide a column is.
        let late = |n: usize| (0..60).map(|i| json!([if i == n { &long[..30] } else { "Tea" }, &long[..30]])).collect::<Vec<_>>();
        assert!(fits(late(10).iter()) && !fits(late(55).iter()));
    }

    #[test]
    fn a_page() {
        let v = view(json!({
            "title": "Tides", "subtitle": "Den Helder",
            "cards": [{ "kind": "stat", "value": 3, "unit": "m", "label": "now", "menu": [{ "label": "Delete", "args": "rm", "danger": true }] }],
            "buttons": [{ "label": "Add", "args": ["add", 5], "page": "plugin" }, { "label": "Say nothing" }],
            "previous": { "label": "May", "args": "may" }, "refresh": { "args": "" },
            "views": [{ "label": "Day", "args": "day" }, { "label": "Week", "args": "week", "on": true }],
        }));
        assert_eq!((v.title.as_str(), &v.tabs[..], v.tab), ("Tides", &["Day".to_string(), "Week".into()][..], 1));
        assert_eq!(v.cards[0]["text"][0]["text"], "Den Helder", "the tabs need the room behind the title");
        assert_eq!((&v.cards[1]["stat"], &v.cards[1]["label"]), (&json!("3 m"), &json!("now")));
        let does = |b: &Value| (v.action(b["id"].as_str().unwrap()).unwrap().clone(), b["label"].clone(), b["tone"].clone());
        let all: Vec<_> = v.buttons.iter().map(does).collect();
        let labels: Vec<_> = all.iter().map(|(_, l, t)| (l.as_str().unwrap(), t.as_str().unwrap())).collect();
        assert_eq!(labels, [("‹ May", "normal"), ("Add", "accent"), ("Refresh", "normal")]);
        let below = &v.cards[2]["buttons"][0];
        assert_eq!((&below["label"], &below["tone"], does(below).0.what), (&json!("Delete"), &json!("error"), What::Run("rm".into())));
        assert!(all[1].0.what == What::Run("add 5".into()) && all[1].0.above && !all[0].0.above);
    }

    /// The layout never loses anything without a word.
    #[test]
    fn a_page_with_many_parts() {
        let table = |cells: &[&str]| marks::table(&[cells.iter().map(|c| c.to_string()).collect()], false);
        let stat = json!({ "kind": "stat", "value": "the end" });
        let words = |v: &View| json!(v.cards).to_string();
        // Sentences and tables that take turns: one card with all of it, and the card after it is there.
        let rooms: Vec<String> = (0..30).map(|i| format!("Room {i}.\n{}", table(&["warm", "20"]))).collect();
        let v = view(json!({ "title": "x", "cards": [{ "kind": "text", "text": rooms.join("\n") }, stat] }));
        assert_eq!((v.cards.len(), words(&v).contains("Room 29."), words(&v).contains("the end")), (2, true, true));
        // A few of them have columns.
        let v = view(json!({ "title": "x", "cards": [{ "kind": "text", "text": rooms[..3].join("\n") }, stat] }));
        assert_eq!(v.cards.len(), 7);
        // Many texts with one table each, and many cards.
        let texts = |n: usize| (0..n).map(|i| json!({ "kind": "text", "text": rooms[i % 30] })).collect::<Vec<_>>();
        let v = view(json!({ "title": "x", "cards": texts(40) }));
        assert!(v.cards.len() == 40 && v.cards.iter().all(|c| c["text"].is_array()));
        let v = view(json!({ "title": "x", "cards": texts(60) }));
        assert_eq!((v.cards.len(), &v.cards[45]["text"][0]["text"]), (46, &json!("… and 15 more cards. A page has room for 45")));
        // What a table would cut off, or not take at all.
        let v = view(json!({ "title": "x", "cards": [{ "kind": "text", "text": table(&["long ".repeat(20).as_str(), "x"]) }] }));
        assert!(v.cards.len() == 1 && v.cards[0]["text"].is_array(), "{}", words(&v));
        let long = vec![table(&["a", "b"]); 1500].join("\n");
        assert!(view(json!({ "title": "x", "cards": [{ "kind": "text", "text": long }] })).cards[0]["text"].is_array());
    }

    /// What stands behind a title is never what gets cut off.
    #[test]
    fn a_long_title() {
        let page = |title: &str| view(json!({ "title": title, "subtitle": "24 December 2026", "cards": [{ "kind": "stat", "value": 1 }] }));
        let v = page("Tides");
        assert_eq!((v.title.as_str(), v.cards.len()), ("Tides · 24 December 2026", 1));
        let long = "How the tides of the northern sea were counted";
        let v = page(long);
        assert_eq!((v.title.as_str(), &v.cards[0]["text"][0]["text"], v.cards.len()), (long, &json!("24 December 2026"), 2));
    }

    #[test]
    fn what_a_page_must_have() {
        let zone = |_: &str| Err("unknown".into());
        let error = |page: Value| View::default().page(&page, &Around { now: NOW, turned: &BTreeSet::new(), zone: &zone }).unwrap_err();
        assert!(error(json!({ "title": "x" })).contains("cards is needed"));
        assert!(error(json!({ "cards": [{ "value": 1 }] })).contains("card 1: kind is needed"));
        assert!(error(json!({ "cards": [{ "kind": "stat" }, { "kind": "hologram" }] })).contains("card 2: there is no card 'hologram'"));
    }

    #[test]
    fn rows_and_what_they_do() {
        let v = card(json!({ "kind": "list", "items": [
            { "title": "Tea", "done": true, "trailing": "2 left", "icon": "local_cafe", "tap": { "args": "tick 1" }, "menu": [{ "label": "Remove", "args": "rm 1" }] },
            { "title": "Read", "icon": "📖", "range": { "low": 3, "high": 8.5 } },
        ]}));
        let rows = &v.cards[0]["list"];
        assert_eq!((&rows[0]["title"], &rows[0]["check"], &rows[0]["note"]), (&json!("Tea"), &json!(true), &json!("2 left")));
        assert_eq!(v.action(rows[0]["id"].as_str().unwrap()).unwrap().what, What::Run("tick 1".into()));
        assert_eq!(v.action(rows[0]["buttons"][0]["id"].as_str().unwrap()).unwrap().what, What::Run("rm 1".into()));
        assert_eq!((&rows[1]["title"], &rows[1]["note"]), (&json!("📖 Read"), &json!("3 to 8.5")));
        // Enter on a row that does nothing.
        assert!(v.action(rows[1]["id"].as_str().unwrap()).is_none());
    }

    #[test]
    fn charts() {
        let v = card(
            json!({ "kind": "chart", "points": [1, 2, null, 4], "labels": ["Mon", "Thu"], "goal": { "value": 3 }, "marks": [{ "at": 4, "label": "Best" }] }),
        );
        assert_eq!(v.cards[0]["labels"], json!(["Mon", "", "", "Thu"]));
        assert_eq!((&v.cards[0]["series"][0]["values"], &v.cards[0]["series"][1]["name"]), (&json!([1.0, 2.0, null, 4.0]), &json!("Goal")));
        assert_eq!(v.cards[1]["text"][0]["text"], "Thu: Best");
        // Ticks become a calendar: a line for each week that they touch, under the names of the days.
        let v = card(json!({ "kind": "chart", "style": "dots", "points": vec![1; 14], "last": "2026-12-20" }));
        let lines = items(&v.cards[0]["grid"]).iter().filter(|p| **p == "\n").count();
        assert_eq!(lines, 2, "{:?}", v.cards[0]);
    }

    #[test]
    fn two_sides() {
        let v = card(
            json!({ "kind": "versus", "score": "2–1", "turn": 2, "sides": [{ "name": "Reds" }, { "name": "Blues", "text": "67'" }], "caption": "Cup" }),
        );
        assert_eq!(v.cards[0]["table"], json!([["Reds", "2", ""], ["● Blues", "1", "67'"]]));
        assert_eq!(v.cards[1]["text"][0]["text"], "Cup");
    }

    #[test]
    fn things_that_move() {
        let v = card(json!({ "kind": "countdown", "to": NOW + 90, "label": "Tea" }));
        assert_eq!((&v.cards[0]["stat"], v.every), (&json!("1:30"), Some(1.0)));
        let v = card(json!({ "kind": "countdown", "since": NOW - 3 * 86400 }));
        assert_eq!((&v.cards[0]["stat"], v.every), (&json!("3 days"), Some(60.0)));
        assert_eq!(card(json!({ "kind": "text", "text": "x" })).every, None);
    }

    /// Both buttons of a counter say the new number, so that a second tap on an old page does nothing twice.
    #[test]
    fn a_counter() {
        let v = card(json!({ "kind": "counter", "value": 0.2, "step": 0.1, "min": 0.2, "tap": { "args": "set" } }));
        let buttons = items(&v.cards[1]["buttons"]);
        let one = v.action(buttons[0]["id"].as_str().unwrap()).unwrap();
        assert_eq!((buttons.len(), one.label.as_str(), &one.what), (1, "+ 0.1", &What::Run("set 0.3".into())));
    }
}
