//! Is a page that takes the place of another one the next page, or the same one with news? Nobody says so: a plugin only shows its page again, after
//! "Older" as after "Delete". So what is on both is compared.
use launcher_core::Line;
use launcher_core::page::{Body, Card, Field, Page, Row};
use std::collections::HashSet;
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
    fn new(page: &Page) -> Read {
        let mut read = Read::default();
        page.cards.iter().for_each(|c| read.card(c));
        read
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
            Body::List { rows, .. } => rows.iter().for_each(|r| self.add(&r.title, said(r))),
            Body::Table { rows, .. } => rows.iter().for_each(|r| self.add(r.first(), r)),
            Body::Chart { series, labels, .. } => {
                let names: Vec<_> = series.iter().map(|s| &s.name).collect();
                self.add((&card.title, names), (&card.title, labels))
            }
            Body::Form { fields, .. } => fields.iter().for_each(|f| self.add((&f.id, &f.label), (&f.id, &f.label))),
            Body::Shader { source, .. } => self.add(source, source),
            // A game changes all the time. And buttons are often the same on all pages.
            Body::Grid(_) | Body::Buttons(_) => {}
        }
    }
}

/// Less than half of the shorter one is on the other one too. A list that only grew or shrank is the same.
fn little(old: &HashSet<u64>, new: &HashSet<u64>) -> bool {
    old.intersection(new).count() * 2 < old.len().min(new.len())
}

/// The page has turned: somebody who reads it wants to begin at its beginning.
pub fn turned(old: &Page, new: &Page) -> bool {
    let known = |c: &Card| old.cards.iter().any(|o| o.id == c.id);
    // Only a title and buttons: "Delete Tools?".
    let Some(first) = new.cards.first() else { return old.title != new.title };
    // Something new above all the rest, such as what went wrong, has to be seen as well.
    if !known(first) {
        return true;
    }
    let (before, now) = (Read::new(old), Read::new(new));
    little(&before.names, &now.names) || old.title != new.title && little(&before.whole, &now.whole)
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
    use super::{asks_else, turned};
    use launcher_core::page::{Body, Card, Field, Input, Page, Row};
    use launcher_core::{Line, Tone};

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
