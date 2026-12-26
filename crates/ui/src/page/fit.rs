//! Keeps a page to a size that can be drawn. Text is laid out in full for each frame, and a window that does so with fifty thousand lines
//! stands still. Only for showing: values of fields and names that the plugin gets back stay as they are.
use launcher_core::page::{Body, Card, Input, Page, Series};
use launcher_core::{Line, Span, Tone};

/// Text, code and grids of a whole page together.
const LINES: usize = 1000;
const LETTERS: usize = 100_000;
/// Of one line.
const LINE: usize = 2000;
/// Of a title, a cell or a label.
const TITLE: usize = 300;
/// All charts of a page together. It is as much as one chart of a plugin can have, so a single one is always whole.
const VALUES: usize = 40_000;

/// Of the buttons in one card. A plugin can't send as many.
const BUTTONS: usize = 50;

/// What there is still room for.
struct Room {
    lines: usize,
    letters: usize,
    values: usize,
}

/// The first `most` letters, and how many there are after them.
fn split(text: &str, most: usize) -> (&str, usize) {
    match text.char_indices().nth(most) {
        Some((at, _)) => (&text[..at], text[at..].chars().count()),
        None => (text, 0),
    }
}

fn short(text: &mut String, most: usize) {
    if let (kept, 1..) = split(text, most) {
        *text = format!("{kept}…");
    }
}

fn more(n: usize, what: &str) -> String {
    format!("… {n} more {what}{}", if n == 1 { "" } else { "s" })
}

/// Where the content itself has no place to say so.
fn say(text: &mut String, lost: usize, what: &str) {
    if lost > 0 {
        *text = [text.as_str(), &more(lost, what)].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("  ");
    }
}

fn values(series: &[Series]) -> usize {
    series.iter().map(|s| s.values.len()).sum()
}

impl Room {
    fn new<'a>(others: impl Iterator<Item = &'a Card>) -> Room {
        let mut room = Room { lines: LINES, letters: LETTERS, values: VALUES };
        for card in others {
            if let Body::Chart { series, .. } = &card.body {
                room.values = room.values.saturating_sub(values(series));
            }
            let (lines, letters) = match &card.body {
                Body::Text(lines) | Body::Grid(lines) => {
                    (lines.len(), lines.iter().flat_map(|l| &l.0).map(|s| s.text.chars().count()).sum())
                }
                Body::Code { text, .. } => (text.lines().count(), text.chars().count()),
                _ => (0, 0),
            };
            room.lines = room.lines.saturating_sub(lines);
            room.letters = room.letters.saturating_sub(letters);
        }
        room
    }

    fn full(&self) -> bool {
        self.lines == 0 || self.letters == 0
    }

    fn text(&mut self, lines: &mut Vec<Line>) {
        let all = lines.len();
        let mut kept = 0;
        while kept < all && !self.full() {
            self.line(&mut lines[kept]);
            kept += 1;
        }
        lines.truncate(kept);
        if kept < all {
            lines.push(Line::toned(&more(all - kept, "line"), Tone::Dim));
        }
    }

    fn line(&mut self, line: &mut Line) {
        let (mut left, mut lost) = (LINE.min(self.letters), 0);
        for span in &mut line.0 {
            let (kept, gone) = split(&span.text, left);
            let length = kept.len();
            left -= kept.chars().count();
            span.text.truncate(length);
            lost += gone;
        }
        if lost > 0 {
            line.0.retain(|s| !s.text.is_empty());
            line.0.push(Span { text: more(lost, "character"), tone: Tone::Dim, bold: false });
        }
        self.lines -= 1;
        self.letters -= LINE.min(self.letters) - left;
    }

    fn code(&mut self, text: &mut String, language: &mut String) {
        let mut fits = String::new();
        let mut all = text.lines();
        while !self.full()
            && let Some(line) = all.next()
        {
            let (kept, lost) = split(line, LINE.min(self.letters));
            self.lines -= 1;
            self.letters -= kept.chars().count();
            fits.push_str(kept);
            if lost > 0 {
                fits.push_str(&more(lost, "character"));
            }
            fits.push('\n');
        }
        let lost = all.count();
        *text = fits;
        // Not into the code, where it would look like a part of it.
        say(language, lost, "line");
    }

    /// How many values are left out. Values of several series that belong together stand above each other, so all series end at the same place.
    fn chart(&mut self, series: &mut [Series], labels: &mut Vec<String>) -> usize {
        let all = values(series);
        if all > self.values {
            let count = series.iter().map(|s| s.values.len()).max().unwrap_or(1);
            let fits = self.values / series.len();
            series.iter_mut().for_each(|s| s.values.truncate(fits));
            // The names below reach from the first value to the last.
            labels.truncate(labels.len() * fits / count);
        }
        let kept = values(series);
        self.values -= kept;
        all - kept
    }
}

pub fn page(page: &mut Page) {
    let words = [&mut page.title].into_iter().chain(&mut page.tabs).chain(page.buttons.iter_mut().map(|b| &mut b.label));
    words.chain(page.keys.iter_mut().map(|k| &mut k.1)).for_each(|t| short(t, TITLE));
    let mut room = Room::new([].into_iter());
    page.cards.iter_mut().for_each(|c| one(c, &mut room));
}

/// A new version of one card, beside the others.
pub fn card<'a>(card: &mut Card, others: impl Iterator<Item = &'a Card>) {
    one(card, &mut Room::new(others));
}

fn one(card: &mut Card, room: &mut Room) {
    let title = |t: &mut String| short(t, TITLE);
    title(&mut card.title);
    match &mut card.body {
        Body::Text(lines) | Body::Grid(lines) => room.text(lines),
        Body::Code { text, language } => {
            title(language);
            room.code(text, language);
        }
        Body::Stat { value, label, .. } => [value, label].into_iter().for_each(title),
        Body::Progress { label, .. } => title(label),
        Body::List { rows, empty, .. } => {
            title(empty);
            for row in rows {
                [&mut row.title, &mut row.subtitle, &mut row.note, &mut row.value]
                    .into_iter()
                    .chain(row.buttons.iter_mut().map(|b| &mut b.label))
                    .for_each(title);
            }
        }
        Body::Table { head, rows, .. } => head.iter_mut().chain(rows.iter_mut().flatten()).for_each(title),
        Body::Chart { series, labels, unit, .. } => {
            series.iter_mut().map(|s| &mut s.name).chain(labels.iter_mut()).chain([unit]).for_each(title);
            let lost = room.chart(series, labels);
            say(&mut card.title, lost, "value");
        }
        Body::Gallery { tiles, .. } => tiles.iter_mut().flat_map(|t| [&mut t.title, &mut t.note]).for_each(title),
        Body::Form { fields, submit } => {
            title(submit);
            for field in fields {
                title(&mut field.label);
                [&mut field.help, &mut field.warn].into_iter().for_each(|t| short(t, LINE));
                if let Input::Text { hint, .. } = &mut field.input {
                    title(hint);
                }
            }
        }
        Body::Buttons(all) => {
            let lost = all.len().saturating_sub(BUTTONS);
            all.truncate(BUTTONS);
            all.iter_mut().for_each(|b| title(&mut b.label));
            say(&mut card.title, lost, "button");
        }
        Body::Image(_) | Body::Shader { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::page::ChartKind;

    fn text(lines: &[&str]) -> Card {
        Card { id: "t".into(), title: String::new(), column: 0, body: Body::Text(lines.iter().map(|l| Line::plain(l)).collect()) }
    }
    fn code(text: String) -> Card {
        Card { id: "c".into(), title: String::new(), column: 0, body: Body::Code { text, language: "Lua".into() } }
    }
    fn lines(card: &Card) -> Vec<String> {
        match &card.body {
            Body::Text(lines) => lines.iter().map(Line::text).collect(),
            Body::Code { text, language } => text.lines().map(String::from).chain([language.clone()]).collect(),
            _ => unreachable!(),
        }
    }
    fn cut(cards: Vec<Card>) -> Vec<Vec<String>> {
        let mut all = Page { cards, ..Page::default() };
        page(&mut all);
        all.cards.iter().map(lines).collect()
    }

    #[test]
    fn what_fits_stays_as_it_is() {
        let some = vec![text(&["a", "", "ö"]), code("x\n\n  y".into())];
        assert_eq!(cut(some), [vec!["a", "", "ö"], vec!["x", "", "  y", "Lua"]]);
    }

    #[test]
    fn a_page_has_so_many_lines_together() {
        let many = |n: usize| vec!["é"; n];
        let all = cut(vec![text(&many(700)), code("x\n".repeat(50_000)), text(&many(5))]);
        assert_eq!(all[0].len(), 700);
        assert_eq!((all[1].len(), all[1][300].as_str()), (301, "Lua  … 49700 more lines"));
        assert_eq!(all[2], ["… 5 more lines"]);
        // Nor does it grow with cards that come one by one.
        let (old, mut new) = (text(&many(999)), text(&many(2)));
        card(&mut new, [&old].into_iter());
        assert_eq!(lines(&new), ["é", "… 1 more line"]);
    }

    #[test]
    fn all_charts_share_their_values() {
        let chart = |series: usize, values: usize, labels: usize| {
            let series = vec![Series { name: "s".into(), values: vec![Some(1.); values] }; series];
            let body = Body::Chart { kind: ChartKind::Line, series, labels: vec!["l".into(); labels], unit: String::new(), selected: None };
            Card { id: "c".into(), title: "Rain".into(), column: 0, body }
        };
        // Title, values of each series, number of labels.
        let sizes = |card: &Card| match &card.body {
            Body::Chart { series, labels, .. } => {
                (card.title.clone(), series.iter().map(|s| s.values.len()).collect::<Vec<_>>(), labels.len())
            }
            _ => unreachable!(),
        };
        let cut = |cards: Vec<Card>| {
            let mut all = Page { cards, ..Page::default() };
            page(&mut all);
            all.cards.iter().map(sizes).collect::<Vec<_>>()
        };
        let whole = |series, values: usize, labels| ("Rain".to_string(), vec![values; series], labels);
        assert_eq!(cut(vec![chart(20, 2000, 2000)]), [whole(20, 2000, 2000)], "one alone");
        assert_eq!(cut(vec![chart(1, 365, 12); 50]), vec![whole(1, 365, 12); 50], "many small ones");

        // With a name for each value they still belong together, and of the months of two years the first twelve stay.
        let all = cut(vec![chart(19, 2000, 0), chart(2, 2000, 2000), chart(1, 2, 2)]);
        assert_eq!(
            all,
            [whole(19, 2000, 0), ("Rain  … 2000 more values".into(), vec![1000; 2], 1000), ("Rain  … 2 more values".into(), vec![0], 0)]
        );
        assert_eq!(cut(vec![chart(19, 2000, 0), chart(2, 2000, 24)])[1].2, 12);
        // The worst that a plugin can send.
        let total: usize = cut(vec![chart(20, 2000, 5); 50]).iter().flat_map(|c| &c.1).sum();
        assert_eq!(total, VALUES);

        // Series of different length end at the same place, and one card that comes later counts those that are there.
        let (old, mut new) = (chart(19, 2000, 0), chart(2, 1900, 0));
        let Body::Chart { series, .. } = &mut new.body else { unreachable!() };
        series[0].values.truncate(500);
        card(&mut new, [&old].into_iter());
        assert_eq!(sizes(&new).1, [500, 1000]);
        assert_eq!(new.title, "Rain  … 900 more values");
    }

    #[test]
    fn and_so_many_letters() {
        let long = "ü".repeat(300_000);
        assert_eq!(cut(vec![text(&[&long])])[0], ["ü".repeat(2000) + "… 298000 more characters"]);
        assert_eq!(cut(vec![code(long.clone())])[0], ["ü".repeat(2000) + "… 298000 more characters", "Lua".into()]);
        let line = "ü".repeat(2000);
        let all = cut(vec![text(&[line.as_str(); 60])]);
        assert_eq!((all[0].len(), all[0][50].as_str()), (51, "… 10 more lines"));
        // Spans of one line count together.
        let span = |n| Span { text: "ü".repeat(n), tone: Tone::Good, bold: true };
        let mut one = Line(vec![span(1500), span(1500), span(10)]);
        Room { lines: 5, letters: 5000, values: 0 }.line(&mut one);
        assert_eq!(one.0.iter().map(|s| s.text.chars().count()).collect::<Vec<_>>(), [1500, 500, 22]);

        let mut all = Page { title: long.clone(), cards: vec![text(&[])], ..Page::default() };
        all.cards[0].body = Body::Table { head: vec![long.clone()], rows: vec![vec![long]], sort: false };
        page(&mut all);
        assert_eq!(all.title.chars().count(), 301);
        assert!(
            matches!(&all.cards[0].body, Body::Table { head, rows, .. } if head[0].chars().count() + rows[0][0].chars().count() == 602)
        );
    }

    #[test]
    fn far_too_many_buttons() {
        let button = |i: usize| launcher_core::page::Button { id: i.to_string(), label: "Press ".repeat(100), tone: Tone::Normal };
        let mut inside = Card { id: "b".into(), title: "All".into(), column: 0, body: Body::Buttons((0..60).map(button).collect()) };
        card(&mut inside, [].into_iter());
        let Body::Buttons(all) = &inside.body else { unreachable!() };
        assert_eq!((all.len(), all[0].label.chars().count(), inside.title.as_str()), (50, TITLE + 1, "All  … 10 more buttons"));
    }
}
