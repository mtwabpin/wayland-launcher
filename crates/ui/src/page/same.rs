//! Is a page that takes the place of another one the next page, or the same one with news? Nobody says so: a plugin only shows its page again, after
//! "Older" as after "Delete". So what is on both is compared.
use launcher_core::Line;
use launcher_core::page::{Body, Card, Field, Page, Row};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

/// What somebody reads on a page.
#[derive(Default)]
struct Read {
    /// What things are called.
    names: HashSet<u64>,
    /// The same with their values.
    whole: HashSet<u64>,
}

fn number(what: impl Hash) -> u64 {
    let mut all = DefaultHasher::new();
    what.hash(&mut all);
    all.finish()
}

/// The start of a title that only counts or marks it: "[x] Tea", "✓ Tea", and "1. Tea" if `counted`.
fn bare(title: &str, counted: bool) -> &str {
    let mut rest = title;
    if let Some((_, after)) = number_before(rest).filter(|_| counted) {
        rest = after;
    }
    let boxed = rest.trim_start().strip_prefix(['[', '(']).and_then(|r| r.split_once([']', ')']));
    if let Some((_, after)) = boxed.filter(|(sign, _)| sign.chars().count() < 2) {
        rest = after;
    }
    let rest = rest.trim_matches(|c: char| !c.is_alphanumeric());
    if rest.is_empty() { title } else { rest }
}
/// "1. Tea" and "1) Tea".
fn number_before(title: &str) -> Option<(usize, &str)> {
    let end = title.find(|c: char| !c.is_ascii_digit())?;
    Some((title[..end].parse().ok()?, title[end..].strip_prefix(['.', ')'])?))
}
/// The titles count the rows. A date such as "3. January" doesn't.
fn counted(rows: &[Row]) -> bool {
    rows.iter().enumerate().all(|(i, r)| number_before(&r.title).is_some_and(|(n, _)| n == i + 1))
}
/// What a row says without its numbers, if it has no name of its own: then it is called what it says. The layer for Kolahal's plugins makes a name of what
/// the row does and what it says, see `row_name` there, and only the second part may change.
pub fn no_name(row: &Row) -> Option<(&str, String)> {
    let hash = |t: &str| t.len() == 17 && t.starts_with('a') && t[1..].bytes().all(|b| b.is_ascii_hexdigit());
    let made = |id: &'_ str| id.split_once('~').is_some_and(|(does, says)| hash(does) && says.get(..17).is_some_and(hash));
    let does = if row.id == row.title { "" } else { row.id.get(..17).filter(|_| made(&row.id))? };
    Some((does, letters(&row.title)))
}
/// A title without its numbers: "Timer 641 s" is the same thing a second later.
pub fn letters(title: &str) -> String {
    let all: String = bare(title, false).chars().filter(|c| !c.is_numeric()).collect();
    if all.chars().any(char::is_alphabetic) { all } else { title.into() }
}

/// Ids that say which row is which. Many plugins only count the rows with them, and then another list has the same ones: 1, 2, 3 or a, b, c.
fn own_ids(old: &[Row], new: &[Row]) -> bool {
    fn split(id: &str) -> Option<(&str, u64)> {
        let mut letters = id.chars();
        if let (Some(one @ ('a'..='z' | 'A'..='Z')), None) = (letters.next(), letters.next()) {
            return Some(("", one as u64));
        }
        let end = id.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        Some((&id[..end], id[end..].parse().ok()?))
    }
    let from = |rows: &'_ [Row]| {
        let (name, first) = split(&rows.first()?.id)?;
        let goes_on = |(i, r): (usize, &Row)| split(&r.id).is_some_and(|(n, at)| n == name && at.checked_sub(first) == Some(i as u64));
        rows.iter().enumerate().all(goes_on).then(|| (name.to_string(), first))
    };
    let (a, b) = (from(old), from(new));
    a.is_none() || a != b
}

/// For each new row which of the old ones it is: by its id, or by its title. `loose`: numbers in the title don't count.
fn same_rows(old: &[Row], new: &[Row], loose: bool) -> Vec<Option<usize>> {
    let own = own_ids(old, new);
    let title = |r: &Row, counted: bool| if loose { letters(bare(&r.title, counted)) } else { bare(&r.title, counted).to_string() };
    // The layer for Kolahal calls a row that does nothing by its place, "-3".
    let id = |r: &Row| own && !r.id.is_empty() && !r.id.strip_prefix('-').is_some_and(|n| n.parse::<usize>().is_ok());
    let ids: HashMap<&str, usize> = old.iter().enumerate().filter(|(_, r)| id(r)).map(|(i, r)| (r.id.as_str(), i)).collect();
    let mut titles: HashMap<String, Vec<usize>> = HashMap::new();
    let (before, now) = (counted(old), counted(new));
    old.iter().enumerate().rev().for_each(|(i, r)| titles.entry(title(r, before)).or_default().push(i));
    let mut one = |r: &Row| ids.get(r.id.as_str()).copied().or_else(|| titles.get_mut(&title(r, now))?.pop());
    new.iter().map(&mut one).collect()
}

/// What a row says, whatever its id is.
pub fn said(row: &Row) -> u64 {
    number((&row.title, &row.subtitle, &row.note))
}

/// Enough of a picture to tell it from another one.
fn picture(bytes: &[u8]) -> u64 {
    let some: Vec<u8> = bytes.iter().step_by(bytes.len() / 512 + 1).copied().collect();
    number((bytes.len(), some))
}

impl Read {
    /// Of two versions of a page. The rows of a list are called by the row that they were on the old one.
    fn both(old: &Page, new: &Page) -> (Read, Read) {
        let (mut before, mut now) = (Read::default(), Read::default());
        for card in &old.cards {
            before.card(card);
            before.rows(card, |i| i);
        }
        for card in &new.cards {
            now.card(card);
            let was = same_rows(rows(old, &card.id), rows(new, &card.id), false);
            now.rows(card, |i| was[i].unwrap_or(usize::MAX - i));
        }
        (before, now)
    }
    fn rows(&mut self, card: &Card, name: impl Fn(usize) -> usize) {
        let Body::List { rows, .. } = &card.body else { return };
        let counted = counted(rows);
        for (i, r) in rows.iter().enumerate() {
            let name = (&card.id, name(i));
            self.add(name, (name, bare(&r.title, counted), &r.subtitle, &r.note));
        }
    }
    fn add(&mut self, name: impl Hash, whole: impl Hash) {
        self.names.insert(number(name));
        self.whole.insert(number(whole));
    }
    fn card(&mut self, card: &Card) {
        match &card.body {
            Body::Text(lines) => lines.iter().map(Line::text).filter(|t| !t.trim().is_empty()).for_each(|t| self.add(&t, &t)),
            Body::Stat { value, label, .. } => self.add((&card.title, label), (&card.title, label, value)),
            Body::Progress { label, .. } => self.add(&card.title, (&card.title, label)),
            Body::Image(p) => self.add(picture(&p.0), picture(&p.0)),
            Body::Gallery { tiles, .. } => tiles.iter().for_each(|t| self.add(&t.id, &t.id)),
            Body::Code { text, .. } => self.add(text, text),
            Body::Table { rows, .. } => rows.iter().for_each(|r| self.add(r.first(), r)),
            Body::Chart { series, labels, .. } => {
                let names: Vec<_> = series.iter().map(|s| &s.name).collect();
                self.add((&card.title, names), (&card.title, labels))
            }
            Body::Form { fields, .. } => fields.iter().for_each(|f| self.add((&f.id, &f.label), (&f.id, &f.label))),
            Body::Shader { source, .. } => self.add(source, source),
            // A game changes all the time. Buttons are often the same on all pages. And for lists see `rows`.
            Body::Grid(_) | Body::Buttons(_) | Body::List { .. } => {}
        }
    }
}

/// Less than such a part of the shorter one is on the other one too. A list that only grew or shrank is the same.
fn less(part: f32, old: &HashSet<u64>, new: &HashSet<u64>) -> bool {
    (old.intersection(new).count() as f32) < old.len().min(new.len()) as f32 * part
}

/// The rows of the list in this card, if it is one.
fn rows<'a>(page: &'a Page, card: &str) -> &'a [Row] {
    match page.cards.iter().find(|c| c.id == card).map(|c| &c.body) {
        Some(Body::List { rows, .. }) => rows,
        _ => &[],
    }
}

/// The page has turned: somebody who reads it wants to begin at its beginning. `list`: the card with the list in which they pressed something.
/// `goes_on`: they pressed a button that says something else now, as one for the next part does. "Refresh" stays what it is.
pub fn turned(old: &Page, new: &Page, list: Option<&str>, goes_on: bool) -> bool {
    let known = |c: &Card| old.cards.iter().any(|o| o.id == c.id);
    // Only a title and buttons: "Delete Tools?".
    let Some(first) = new.cards.first() else { return old.title != new.title };
    // Something new above all the rest, such as what went wrong, has to be seen as well.
    if !known(first) {
        return true;
    }
    // Whoever does something to a row stays there, as long as it still is that list. All its titles may be new: numbers, or how much time is left.
    let (before, now) = list.map_or((&[][..], &[][..]), |card| (rows(old, card), rows(new, card)));
    let still = same_rows(before, now, true).iter().flatten().count();
    if still > 0 && still * 2 >= before.len().min(now.len()) {
        return false;
    }
    let (before, now) = Read::both(old, new);
    // A title that only counts is no other one: "Timer 4:59", "3 of 7 done".
    let words = |title: &str| title.chars().filter(|c| !c.is_numeric()).collect::<String>();
    let other = words(&old.title) != words(&new.title);
    // A single thing can be a clock and says nothing. And of more than a few, some may be on every page, such as links.
    let things = before.whole.len().min(now.whole.len());
    let part = if other && things > 3 { 0.66 } else { 0.5 };
    less(0.5, &before.names, &now.names) || things > 1 && (other || goes_on) && less(part, &before.whole, &now.whole)
}

/// Does the launcher's own question ask for something else now? What the user has chosen in it doesn't count, nor a warning about that.
pub fn asks_else(old: &Page, new: &Page) -> bool {
    let alike = |(a, b): (&Card, &Card)| {
        let same = match (&a.body, &b.body) {
            (Body::Form { fields: x, submit: s }, Body::Form { fields: y, submit: t }) => {
                let said = |f: &Field| (f.id.clone(), f.label.clone(), f.help.clone(), std::mem::discriminant(&f.input));
                s == t && x.iter().map(said).eq(y.iter().map(said))
            }
            (x, y) => x == y,
        };
        same && (&a.id, &a.title) == (&b.id, &b.title)
    };
    let around = |p: &Page| (p.title.clone(), p.buttons.clone(), p.cards.len());
    around(old) != around(new) || !old.cards.iter().zip(&new.cards).all(alike)
}

#[cfg(test)]
mod tests {
    use super::{asks_else, bare, letters, own_ids};
    use launcher_core::page::{Body, Card, Field, Input, Page, Picture, Row};
    use launcher_core::{Line, Tone};

    /// After a press on something that isn't in a list.
    fn turned(old: &Page, new: &Page) -> bool {
        super::turned(old, new, None, false)
    }
    fn card(id: &str, body: Body) -> Card {
        Card { id: id.into(), title: String::new(), column: 0, body }
    }
    fn list(rows: &[(&str, &str)]) -> Card {
        let rows = rows.iter().map(|(title, note)| Row { title: title.to_string(), note: note.to_string(), ..Row::default() }).collect();
        card("list", Body::List { rows, search: true, empty: String::new() })
    }
    fn text(id: &str, lines: &[&str]) -> Card {
        card(id, Body::Text(lines.iter().map(|l| Line::plain(l)).collect()))
    }
    fn page(title: &str, cards: Vec<Card>) -> Page {
        Page { title: title.into(), cards, ..Page::default() }
    }

    #[test]
    fn the_next_part_and_news() {
        let births = page("Births", vec![text("about", &["On this day"]), list(&[("Ada", "1815"), ("Alan", "1912"), ("Grace", "1906")])]);
        let older = page("Births", vec![text("about", &["On this day"]), list(&[("Anna", "1715"), ("Bela", "1699"), ("Carl", "1650")])]);
        assert!(turned(&births, &older), "other people, though what stands above them is the same");
        assert!(!turned(&births, &births.clone()));
        // Deleted, added, and other values: the title has the sum in it.
        let spent = |title: &str, rows: &[(&str, &str)]| page(title, vec![list(rows)]);
        let all = spent("Spent · 12", &[("Bread", "4"), ("Tea", "5"), ("Bus", "3")]);
        assert!(!turned(&all, &spent("Spent · 8", &[("Tea", "5"), ("Bus", "3")])));
        assert!(!turned(&all, &spent("Spent · 14", &[("Cake", "2"), ("Bread", "4"), ("Tea", "5"), ("Bus", "3")])));
        assert!(!turned(&all, &spent("Spent · 12", &[("Bread", "9"), ("Tea", "9"), ("Bus", "9")])));
        assert!(!turned(&all, &spent("Spent · 0", &[])), "there is nothing to scroll");
        // More of the same below it.
        let long: Vec<(&str, &str)> = [("Bread", "4"), ("Tea", "5"), ("Bus", "3")].into_iter().chain([("x", ""); 1]).collect();
        assert!(!turned(&all, &spent("Spent · 12", &long)));
    }

    /// With ids and titles.
    fn rows(rows: &[(String, String)]) -> Vec<Row> {
        rows.iter().map(|(id, title)| Row { id: id.clone(), title: title.clone(), ..Row::default() }).collect()
    }
    fn named(title: &str, all: &[(String, String)]) -> Page {
        page(title, vec![card("list", Body::List { rows: rows(all), search: false, empty: String::new() })])
    }

    #[test]
    fn a_press_that_changes_all_titles() {
        let timers = |left: u32, without: Option<u32>, id: fn(u32) -> String| {
            let all: Vec<_> = (1..=60).filter(|n| Some(*n) != without).map(|n| (id(n), format!("Timer {} s", left + n))).collect();
            named(&format!("Timers · {}", all.len()), &all)
        };
        let ids: [fn(u32) -> String; 3] = [|n| format!("t{n}"), |n| format!("{:x}", n * 7919), |n| n.to_string()];
        for id in ids {
            let old = timers(600, None, id);
            for gone in [1, 41, 60] {
                assert!(!super::turned(&old, &timers(599, Some(gone), id), Some("list"), false), "removed");
            }
            assert!(!super::turned(&old, &timers(599, None, id), Some("list"), false), "one of them stopped");
        }
        // The ids are made from what the rows say.
        let fresh =
            |left| named("Timers", &(1..=60).map(|n| (format!("x{}", left * n), format!("Timer {} s", left + n))).collect::<Vec<_>>());
        assert!(!super::turned(&fresh(600), &fresh(599), Some("list"), false));
        // Rows that lead to another list.
        let folder =
            |all: [&str; 3]| named("Folder", &all.iter().zip(1..).map(|(t, n)| (n.to_string(), t.to_string())).collect::<Vec<_>>());
        assert!(super::turned(&folder(["Letters", "Pictures", "Music"]), &folder(["Anna", "Bela", "Carl"]), Some("list"), false));
    }

    #[test]
    fn ids_that_only_count_the_rows() {
        let list = |names: &[&str], id: fn(usize) -> String| {
            named("Births", &names.iter().enumerate().map(|(i, t)| (id(i), t.to_string())).collect::<Vec<_>>())
        };
        let ids: [fn(usize) -> String; 5] =
            [|i| i.to_string(), |i| format!("r{}", i + 1), |i| format!("-{i}"), |i| ((b'a' + i as u8) as char).into(), |_| String::new()];
        for (i, id) in ids.into_iter().enumerate() {
            assert!(turned(&list(&["Ada", "Alan", "Grace"], id), &list(&["Anna", "Bela", "Carl"], id)), "{i}");
            assert!(!turned(&list(&["Ada", "Alan", "Grace"], id), &list(&["Alan", "Grace"], id)), "{i}");
        }
        // Some of the rows do something, and only those have a name (the layer for Kolahal).
        let some = |names: [&str; 4]| {
            let id = |i: usize, t: &str| if i == 1 { format!("a{t}") } else { format!("-{i}") };
            named("Births", &names.iter().enumerate().map(|(i, t)| (id(i, t), t.to_string())).collect::<Vec<_>>())
        };
        assert!(turned(&some(["Ada", "Alan", "Grace", "Kurt"]), &some(["Anna", "Bela", "Carl", "Dora"])));
        // Those that say which row it is.
        let all = |ids: &[&str]| rows(&ids.iter().map(|i| (i.to_string(), String::new())).collect::<Vec<_>>());
        assert!(own_ids(&all(&["1", "2", "3"]), &all(&["1", "3"])) && own_ids(&all(&["tea", "eggs"]), &all(&["tea"])));
        assert!(own_ids(&all(&["1", "2"]), &all(&["3", "4"])) && !own_ids(&all(&["1", "2", "3"]), &all(&["1", "2"])));
    }

    #[test]
    fn numbers_and_signs_before_a_title() {
        // Without ids of its own the id is the title.
        let list = |all: &[&str]| named("Shopping", &all.iter().map(|t| (t.to_string(), t.to_string())).collect::<Vec<_>>());
        assert!(!turned(&list(&["1. Tea", "2. Eggs", "3. Milk"]), &list(&["1. Eggs", "2. Milk"])));
        for ticked in ["✓ Tea", "[x] Tea", "Tea ✓", "(x) Tea", "☑ Tea"] {
            assert!(!turned(&list(&["Tea"]), &list(&[ticked])) && !turned(&list(&["☐ Tea"]), &list(&[ticked])), "{ticked}");
        }
        assert!(turned(&list(&["1. January", "2. January"]), &list(&["3. January", "4. January"])), "the next days");
        let all = [
            ("3. Tea", false),
            ("3. Tea", true),
            ("[ ] Tea", false),
            ("1) [x] Tea", true),
            ("***", false),
            ("", true),
            ("(old) Tea", false),
        ];
        assert_eq!(all.map(|(t, counted)| bare(t, counted)), ["3. Tea", "Tea", "Tea", "Tea", "***", "", "old) Tea"]);
        assert_eq!(["Timer 641 s", "✓ Timer 7 s", "5:00", ""].map(letters), ["Timer  s", "Timer  s", "5:00", ""]);
    }

    #[test]
    fn another_title_with_the_same_names_below_it() {
        let facts = |name: &str, all: [&str; 3]| {
            let rows = ["Symbol", "Mass", "Found"].iter().zip(all).map(|(a, b)| vec![a.to_string(), b.to_string()]).collect();
            page(name, vec![card("facts", Body::Table { head: vec![], rows, sort: false })])
        };
        let iron = facts("Iron", ["Fe", "55.8", "early"]);
        assert!(turned(&iron, &facts("Cobalt", ["Co", "58.9", "1735"])));
        assert!(!turned(&iron, &facts("Iron", ["Fe", "55.845", "very early"])), "the same one, with other values");
        let count = |n: &str| {
            let stat = Body::Stat { value: n.into(), label: "today".into(), tone: Tone::Normal };
            page("Counter", vec![card("stat", stat), text("text", &["A tap counts one."])])
        };
        assert!(!turned(&count("3"), &count("4")));
    }

    #[test]
    fn the_same_links_below_another_text() {
        let comic = |title: &str, picture: u8, words: &str| {
            let links = list(&[("Open the page", ""), ("What it means", "")]);
            page(title, vec![card("picture", Body::Image(Picture(vec![picture; 9].into()))), text("words", &[words]), links])
        };
        let one = comic("Comic 12 Ships", 1, "Nobody sails there.");
        assert!(turned(&one, &comic("Comic 11 Trees", 2, "Nobody climbs them.")));
        assert!(!turned(&one, &comic("Comic 12 Ships, read", 1, "Nobody sails there.")));
    }

    #[test]
    fn a_title_that_only_counts() {
        let all = |title: &str, notes: [&str; 5]| {
            page(title, vec![list(&["Run", "Read", "Water", "Walk", "Sleep"].into_iter().zip(notes).collect::<Vec<_>>())])
        };
        let (old, new) = (["1 s", "2 s", "3 s", "4 s", "5 s"], ["2 s", "3 s", "4 s", "5 s", "6 s"]);
        for (was, is) in [("Timer 4:59", "Timer 5:00"), ("9:59", "10:00"), ("3 of 7 done", "4 of 7 done"), ("Habits · 9", "Habits · 10")]
        {
            assert!(!turned(&all(was, old), &all(is, new)), "{is}");
        }
        // Other words after a tick, and nearly all is as it was.
        let ticked = ["1 s", "2 s", "3 s", "4 s", "done"];
        for (was, is) in [("Habits, Friday", "Habits, Friday"), ("Habits, one is left", "Habits, all done"), ("Habits", "Habits, Friday")] {
            assert!(!turned(&all(was, old), &all(is, ticked)), "{is}");
        }
        assert!(turned(&all("Habits, Friday", old), &all("Habits, Thursday", new)), "the day before");
        let clock = |title: &str, value: &str| {
            page(title, vec![card("time", Body::Stat { value: value.into(), label: "left".into(), tone: Tone::Normal })])
        };
        assert!(!super::turned(&clock("Running", "4:59"), &clock("Paused", "4:58"), None, true), "the same clock");
    }

    /// The same things in each month, for other prices.
    #[test]
    fn a_button_that_goes_on() {
        let prices = |all: [&str; 4]| page("Prices", vec![list(&["Tea", "Bread", "Tea", "Milk"].into_iter().zip(all).collect::<Vec<_>>())]);
        let (old, new) = (prices(["1", "2", "3", "4"]), prices(["5", "6", "7", "8"]));
        assert!(super::turned(&old, &new, None, true));
        assert!(!super::turned(&old, &new, None, false), "the same ones again");
        assert!(!super::turned(&old, &prices(["1", "2", "3", "9"]), None, true), "a switch that is off now, and most is as it was");
    }

    #[test]
    fn what_a_question_asks_for() {
        let ask = |title: &str, why: &str, help: &str, on, warn: &str| {
            let field =
                Field { id: "net".into(), label: "Internet".into(), help: help.into(), warn: warn.into(), input: Input::Switch(on) };
            page(title, vec![text("why", &[why]), card("form", Body::Form { fields: vec![field], submit: "Allow".into() })])
        };
        let first = ask("Weather", "It shows the weather.", "Only weather.example", true, "");
        assert!(!asks_else(&first, &ask("Weather", "It shows the weather.", "Only weather.example", false, "Without it nothing works.")));
        for other in [
            ask("Rain", "It shows the weather.", "Only weather.example", true, ""),
            ask("Weather", "It shows everything.", "Only weather.example", true, ""),
            ask("Weather", "It shows the weather.", "Every address", true, ""),
            page("Weather", first.cards[..1].to_vec()),
        ] {
            assert!(asks_else(&first, &other));
        }
    }

    #[test]
    fn a_form_in_its_place_and_an_error_above_it() {
        let words = page("Words", vec![list(&[("Haus", "house"), ("Baum", "tree")])]);
        let form = page("Rename", vec![card("form", Body::Form { fields: vec![], submit: "Save".into() })]);
        assert!(turned(&words, &form) && turned(&form, &words));
        let mut wrong = words.clone();
        wrong.cards.insert(0, text("error", &["There is no such word."]));
        assert!(turned(&words, &wrong), "it may be far above what is seen");
        assert!(!turned(&wrong, &words));
        assert!(!turned(&words, &page("Words", vec![])));
        let ask = page("Delete Haus?", vec![]);
        assert!(turned(&words, &ask) && turned(&ask, &words), "a question without a text");
    }
}
