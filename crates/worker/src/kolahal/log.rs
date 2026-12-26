//! What a run writes to the log. Kolahal's `log` adds one line, often a hundred of them, and can change each later. So they are kept here
//! and go to the launcher together: text in one block, lines that do something in a list, tables as tables.
use super::cards::{Action, View, What, fits, pieces};
use super::host;
use super::marks::{self, Line, Piece, plain};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// The launcher takes 200 for each run.
const BLOCKS: usize = 180;
/// Of text, in one block. Then only the last one has to be sent again.
const TOGETHER: usize = 100;
/// A plugin that counts up in a line shows it this often.
const PAUSE: Duration = Duration::from_millis(200);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub title: String,
    pub body: String,
    pub error: bool,
    /// `mono`: its columns are made with spaces.
    pub even: bool,
    /// What Enter on it does, and what else it can do.
    pub actions: Vec<Action>,
    pub copy: Option<String>,
    /// Finished blocks, of a page that goes to the log.
    pub blocks: Vec<Block>,
}

type Block = (&'static str, Vec<Value>);

#[derive(Default)]
pub struct Log {
    entries: Vec<Entry>,
    /// What the launcher has: its number, and the block as text.
    sent: Vec<(Value, String)>,
    changed: bool,
    flushed: Option<Instant>,
}

impl Log {
    /// The number of the new line.
    pub fn add(&mut self, e: Entry) -> usize {
        self.entries.push(e);
        self.changed = true;
        self.entries.len()
    }
    pub fn set(&mut self, number: usize, e: Entry) -> Result<(), String> {
        if let Some(old) = number.checked_sub(1).and_then(|n| self.entries.get_mut(n)) {
            *old = e;
            self.changed = true;
            if self.flushed.is_none_or(|t| t.elapsed() >= PAUSE) {
                return self.flush();
            }
        }
        Ok(())
    }
    /// The first line of what it wrote, for a page that shows nothing else.
    pub fn first(&self) -> Option<String> {
        let line = |e: &Entry| {
            plain(&format!("{}\n{}", e.title, e.body))
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .take(2)
                .collect::<Vec<_>>()
                .join(": ")
        };
        self.entries.iter().map(line).find(|l| !l.is_empty())
    }
    pub fn text(&self) -> Vec<Line> {
        self.entries.iter().take(100).flat_map(Entry::lines).take(500).collect()
    }

    /// `page.log`: a page as text, and what its buttons do as rows.
    pub fn page(&mut self, view: &View) -> Result<(), String> {
        let (mut blocks, own) = (view.blocks(), view.presses(&view.buttons));
        blocks.extend((!own.is_empty()).then(|| ("list", vec![own.into()])));
        self.add(Entry { blocks, ..Entry::default() });
        Ok(())
    }

    /// Before anything that takes long, and at the end.
    pub fn flush(&mut self) -> Result<(), String> {
        if !std::mem::take(&mut self.changed) {
            return Ok(());
        }
        self.flushed = Some(Instant::now());
        let mut all = blocks(&self.entries, false);
        // Columns take blocks of their own. Rather none of these than less of the text.
        if all.len() > BLOCKS {
            all = blocks(&self.entries, true);
        }
        if all.len() > BLOCKS {
            let more = all.len() - BLOCKS;
            all.truncate(BLOCKS);
            all.push(("text", vec![format!("… and {more} more parts").into(), "dim".into()]));
        }
        while all.len() < self.sent.len() {
            all.push(("text", vec!["".into()]));
        }
        for (i, (kind, args)) in all.into_iter().enumerate() {
            let text = json!([kind, args]).to_string();
            match self.sent.get_mut(i) {
                Some(old) if old.1 == text => {}
                Some(old) => {
                    host("out.set", [old.0.clone(), kind.into()].into_iter().chain(args).collect())?;
                    old.1 = text;
                }
                None => self.sent.push((host(&format!("out.{kind}"), args)?, text)),
            }
        }
        Ok(())
    }
}

impl Entry {
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Entry {
        Entry { title: title.into(), body: body.into(), ..Entry::default() }
    }

    fn lines(&self) -> Vec<Line> {
        let mut title = marks::lines(&self.title);
        for l in &mut title {
            if let Line::Text(p) = l {
                p.iter_mut().filter(|p| self.error && p.tone.is_empty()).for_each(|p| p.tone = "error");
                p.iter_mut().filter(|_| !self.body.is_empty()).for_each(|p| p.bold = true);
            }
        }
        if !self.body.is_empty() {
            title.extend(marks::lines(&self.body));
        }
        // The title above its text is a sentence.
        for l in title.iter_mut().skip(!self.body.is_empty() as usize).filter(|_| self.even) {
            if let Line::Text(p) = l {
                *l = Line::Even(std::mem::take(p));
            }
        }
        title
    }

    /// As a row that does something. None: its body needs more room, so it stays text, and only what it can do is a row.
    fn row(&self) -> Option<Value> {
        let body = plain(&self.body);
        let small =
            marks::lines(&self.body).iter().all(|l| matches!(l, Line::Text(_))) && body.lines().count() <= 3 && body.chars().count() <= 200;
        let under = body.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" · ");
        (small && !(self.even && !body.is_empty())).then(|| json!({ "title": plain(&self.title).replace('\n', " "), "subtitle": under }))
    }
}

/// A row that does this.
pub fn act(a: &Action, mut row: Value) -> Value {
    match &a.what {
        What::Link(url) => row["open"] = url.as_str().into(),
        What::Run(args) => row["data"] = json!({ "args": args, "label": a.label, "form": a.form, "danger": a.danger }),
        _ => {}
    }
    row
}

/// `flat`: bars and `mono` without columns of their own.
fn blocks(entries: &[Entry], flat: bool) -> Vec<Block> {
    let mut all: Vec<Block> = vec![];
    let (mut text, mut rows): (Vec<Line>, Vec<Value>) = (vec![], vec![]);
    // One row for each button when there is only this one line with buttons, such as a question and its answers: nobody looks for them
    // in a menu. A list of lines with two buttons each would become three times as long.
    let question = entries.iter().filter(|e| !e.actions.is_empty()).count() == 1;
    for (i, e) in entries.iter().enumerate() {
        let doing = !e.actions.is_empty() || e.copy.is_some();
        let apart = question && e.actions.len() > 1;
        let row = if doing && !apart && e.blocks.is_empty() { e.row() } else { None };
        if !e.blocks.is_empty() {
            take_rows(&mut rows, &mut all);
            take_text(&mut text, &mut all);
            all.extend(e.blocks.iter().cloned());
        } else if row.is_none() {
            take_rows(&mut rows, &mut all);
            put(e.lines().into_iter().map(|l| if flat { l.flat() } else { l }).collect(), &mut text, &mut all);
        }
        if doing {
            take_text(&mut text, &mut all);
            match row {
                Some(mut row) => {
                    let first = e.actions.first();
                    row["id"] = i.to_string().into();
                    if let Some(a) = first {
                        let said = [row["subtitle"].as_str().unwrap_or_default(), &a.label]
                            .iter()
                            .filter(|s| !s.is_empty())
                            .copied()
                            .collect::<Vec<_>>()
                            .join(" · ");
                        row["subtitle"] = said.into();
                        row = act(a, row);
                    } else {
                        row["copy"] = e.copy.clone().into();
                    }
                    let mut more: Vec<Value> = e.actions.iter().skip(1).map(|a| act(a, json!({ "title": a.label }))).collect();
                    more.extend(e.copy.iter().filter(|_| first.is_some()).map(|c| json!({ "title": "Copy", "copy": c })));
                    row["more"] = more.into();
                    rows.push(row);
                }
                None => {
                    for (n, a) in e.actions.iter().enumerate() {
                        let label = if a.label.is_empty() { "Open the page" } else { &a.label };
                        rows.push(act(a, json!({ "title": label, "id": format!("{i}-{n}") })));
                    }
                    rows.extend(e.copy.iter().map(|c| json!({ "title": "Copy", "id": format!("{i}-copy"), "copy": c })));
                }
            }
        }
    }
    take_rows(&mut rows, &mut all);
    take_text(&mut text, &mut all);
    all
}

fn take_rows(rows: &mut Vec<Value>, all: &mut Vec<Block>) {
    if !rows.is_empty() {
        all.push(("list", vec![std::mem::take(rows).into()]));
    }
}
fn take_text(text: &mut Vec<Line>, all: &mut Vec<Block>) {
    if !text.is_empty() {
        all.push(("text", vec![pieces(std::mem::take(text))]));
    }
}
/// Lines as blocks of the log. A page has a card for each kind.
pub fn parts(lines: Vec<Line>) -> Vec<Block> {
    let (mut text, mut all) = (vec![], vec![]);
    put(lines, &mut text, &mut all);
    take_text(&mut text, &mut all);
    all
}
/// No column that is empty everywhere, such as the names of bars that have none.
fn narrow(rows: &mut [Vec<String>]) {
    let wide = rows.iter().map(Vec::len).max().unwrap_or(0);
    let full: Vec<bool> = (0..wide).map(|i| rows.iter().any(|r| r.get(i).is_some_and(|c| !c.is_empty()))).collect();
    for r in rows {
        let mut keep = full.iter();
        r.retain(|_| *keep.next().unwrap_or(&true));
    }
}
/// Text and tables, in their order.
fn put(lines: Vec<Line>, text: &mut Vec<Line>, all: &mut Vec<Block>) {
    if text.len() + lines.len() > TOGETHER {
        take_text(text, all);
    }
    let (mut head, mut rows): (Vec<String>, Vec<Vec<String>>) = (vec![], vec![]);
    let words = |cells: Vec<Vec<Piece>>| cells.iter().map(|c| c.iter().map(|p| p.text.as_str()).collect()).collect();
    let done = |head: &mut Vec<String>, rows: &mut Vec<Vec<String>>, all: &mut Vec<Block>| {
        if !rows.is_empty() || !head.is_empty() {
            all.push(("table", vec![json!(std::mem::take(head)), json!(std::mem::take(rows))]));
        }
    };
    let (mut bars, mut even): (Vec<Vec<Vec<Piece>>>, Vec<Line>) = (vec![], vec![]);
    let done_bars = |bars: &mut Vec<Vec<Vec<Piece>>>, all: &mut Vec<Block>| {
        if bars.is_empty() {
            return;
        }
        let lines: Vec<Line> = bars.iter().map(|b| Line::Bar(b.clone()).flat()).collect();
        let mut rows: Vec<Vec<String>> = std::mem::take(bars).into_iter().map(words).collect();
        narrow(&mut rows);
        let rows = json!(rows);
        all.push(if fits(rows.as_array().into_iter().flatten()) {
            ("table", vec![json!([]), rows])
        } else {
            ("text", vec![pieces(lines)])
        });
    };
    let done_even = |even: &mut Vec<Line>, all: &mut Vec<Block>| {
        if !even.is_empty() {
            all.push(("grid", vec![pieces(std::mem::take(even))]));
        }
    };
    for l in lines {
        if !matches!(l, Line::Bar(_)) {
            done_bars(&mut bars, all);
        }
        if !matches!(l, Line::Even(_)) {
            done_even(&mut even, all);
        }
        match l {
            Line::Bar(cells) => {
                take_text(text, all);
                done(&mut head, &mut rows, all);
                bars.push(cells);
            }
            Line::Even(_) => {
                take_text(text, all);
                done(&mut head, &mut rows, all);
                even.push(l);
            }
            Line::Row { head: is_head, cells } => {
                take_text(text, all);
                if is_head {
                    done(&mut head, &mut rows, all);
                    head = words(cells);
                } else {
                    rows.push(words(cells));
                }
            }
            l => {
                done(&mut head, &mut rows, all);
                text.push(l);
            }
        }
    }
    done(&mut head, &mut rows, all);
    done_bars(&mut bars, all);
    done_even(&mut even, all);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rather no columns than less of the text.
    #[test]
    fn many_bars() {
        let bars = |name: &str| [name, "Bread"].map(|n| marks::meter(0.0, 0.5, "accent", n, "1")).join("\n");
        let all = |n: usize| (0..n).map(|i| Entry::new(format!("Day {i}"), bars("Tea"))).collect::<Vec<_>>();
        let kinds = |all: &[Block]| all.iter().map(|b| b.0).collect::<Vec<_>>();
        assert_eq!(kinds(&blocks(&all(2), false)), ["text", "table", "text", "table"]);
        assert!(blocks(&all(120), false).len() > BLOCKS);
        let flat = blocks(&all(120), true);
        assert!(
            flat.len() <= BLOCKS
                && kinds(&flat).iter().all(|k| *k == "text")
                && json!(flat[flat.len() - 1].1).to_string().contains("Day 119")
        );
        // A name that a table would cut off.
        assert_eq!(kinds(&blocks(&[Entry::new("Day", bars(&"long ".repeat(20)))], false)), ["text", "text"]);
    }

    #[test]
    fn lines_become_few_blocks() {
        let table = marks::table(&[vec!["Day".into(), "km".into()], vec!["Mon".into(), "5".into()]], true);
        let link = |title: &str, body: &str| Entry {
            actions: vec![Action {
                what: What::Link("https://example.org".into()),
                label: String::new(),
                form: None,
                danger: false,
                above: false,
            }],
            ..Entry::new(title, body)
        };
        let all = [
            Entry::new("one", ""),
            Entry::new("two", "under it"),
            Entry::new("Runs", format!("This week\n{table}\nWell done")),
            link("A story", "12 points\n3 comments"),
            link("Another", ""),
            link("A long one", &"words ".repeat(100)),
        ];
        let b = blocks(&all, false);
        assert_eq!(b.iter().map(|b| b.0).collect::<Vec<_>>(), ["text", "table", "text", "list", "text", "list"]);
        assert_eq!(
            b[0].1[0],
            json!(["one", "\n", { "text": "two", "bold": true }, "\n", "under it", "\n", { "text": "Runs", "bold": true }, "\n", "This week"])
        );
        assert_eq!(b[1].1, [json!(["Day", "km"]), json!([["Mon", "5"]])]);
        assert_eq!(b[3].1[0][0]["subtitle"], "12 points · 3 comments");
        assert_eq!((b[3].1[0].as_array().unwrap().len(), &b[5].1[0][0]["title"]), (2, &json!("Open the page")));
    }

    #[test]
    fn the_answers_of_a_question_are_all_seen() {
        let run = |label: &str| Action { what: What::Run(label.into()), label: label.into(), form: None, danger: false, above: false };
        let line = |title: &str| Entry { actions: vec![run("Tin"), run("Zinc")], ..Entry::new(title, "") };
        let titles = |b: &Block| b.1[0].as_array().unwrap().iter().map(|r| r["title"].clone()).collect::<Vec<_>>();
        let b = blocks(&[line("What is Sn?")], false);
        assert_eq!((b[0].1[0][0].clone(), titles(&b[1])), (json!("What is Sn?"), vec![json!("Tin"), json!("Zinc")]));
        // In a list of lines, the others are in the menu of each.
        let b = blocks(&[line("one"), line("two")], false);
        assert_eq!((titles(&b[0]), &b[0].1[0][0]["more"][0]["title"]), (vec![json!("one"), json!("two")], &json!("Zinc")));
    }
}
