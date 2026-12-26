//! Styled text. In Kolahal a styled text is normal text with invisible marks in it, so that a plugin can join, cut and compare it like any
//! other. The marks are private characters that no font has; they are taken out again before anything leaves the worker.
use serde_json::{Value, json};

const BASE: u32 = 0x10F100;
const ITEM: u32 = 0x10;
const ROW: u32 = 0x12;
const HEAD: u32 = 0x13;
const CELL: u32 = 0x14;
const LINK: u32 = 0x16;
const LINK_TEXT: u32 = 0x17;
const LINK_END: u32 = 0x18;
const METER: u32 = 0x19;
const STATS: u32 = 0x1A;
const COLOR: u32 = 0x20;
const COLOR_END: u32 = 0x2F;
const LAST: u32 = 0x3F;

/// The order gives each its mark. Only `bold` and `tag` look different here.
const STYLES: [&str; 7] = ["bold", "italic", "underline", "strike", "code", "tag", "mono"];
/// Kolahal's names for colours, and the tones of this launcher.
const COLORS: [(&str, &str); 8] = [
    ("accent", "accent"),
    ("link", "accent"),
    ("info", "info"),
    ("muted", "dim"),
    ("text", "normal"),
    ("good", "good"),
    ("warn", "warn"),
    ("bad", "error"),
];

const ROWS: usize = 50;
const COLUMNS: usize = 8;
/// How wide a bar is, in characters.
const WIDE: usize = 24;

fn mark(n: u32) -> char {
    char::from_u32(BASE + n).unwrap_or(' ')
}
fn number(c: char) -> Option<u32> {
    (c as u32).checked_sub(BASE).filter(|n| *n <= LAST)
}

/// The tone for a colour of Kolahal, or what to write instead.
pub fn tone(call: &str, role: &str) -> Result<&'static str, String> {
    let role = role.trim().to_lowercase();
    COLORS.iter().find(|c| c.0 == role).map(|c| c.1).ok_or_else(|| {
        let known: Vec<&str> = COLORS.iter().map(|c| c.0).collect();
        format!("{call}: no color '{}'\nColors: {}", role.chars().take(24).collect::<String>(), known.join(", "))
    })
}

pub fn style(name: &str, text: &str) -> Option<String> {
    let n = STYLES.iter().position(|s| *s == name)? as u32 * 2;
    Some(format!("{}{text}{}", mark(n), mark(n + 1)))
}
pub fn color(call: &str, role: &str, text: &str) -> Result<String, String> {
    tone(call, role)?;
    let n = COLORS.iter().position(|c| c.0 == role.trim().to_lowercase()).unwrap_or_default() as u32;
    Ok(format!("{}{text}{}", mark(COLOR + n), mark(COLOR_END)))
}
pub fn tag(role: &str, text: &str) -> Result<String, String> {
    color("fmt.tag", role, &style("tag", &text.replace('\n', " ")).unwrap_or_default())
}
pub fn link(text: &str, url: &str) -> String {
    let url: String = plain(url).chars().filter(|c| !c.is_whitespace()).collect();
    format!("{}{url}{}{}{}", mark(LINK), mark(LINK_TEXT), without(text, LINK..=LINK_END).replace('\n', " "), mark(LINK_END))
}
pub fn list(items: &[String], numbered: bool) -> String {
    let line = |(i, s): (usize, &String)| format!("{}{}{s}", mark(ITEM), if numbered { format!("{}. ", i + 1) } else { String::new() });
    items.iter().enumerate().map(line).collect::<Vec<_>>().join("\n")
}
pub fn table(rows: &[Vec<String>], header: bool) -> String {
    let most = ROWS + header as usize;
    let mut lines: Vec<String> = vec![];
    for (i, row) in rows.iter().take(most).enumerate() {
        let start = mark(if header && i == 0 { HEAD } else { ROW });
        lines.push(row.iter().take(COLUMNS).fold(start.to_string(), |line, cell| line + &mark(CELL).to_string() + &part(cell)));
    }
    if rows.len() > most {
        lines.push(format!("+{} more", rows.len() - most));
    }
    lines.join("\n")
}
/// A bar from `from` to `to`, both 0 to 1, with the texts around it.
pub fn meter(from: f64, to: f64, color: &str, label: &str, end: &str) -> String {
    let fit = |n: f64| if n.is_finite() { n.clamp(0.0, 1.0) } else { 0.0 };
    let (from, to) = (fit(from), fit(to));
    format!("{}{from:.4},{:.4},{color}{c}{}{c}{}", mark(METER), to.max(from), part(label), part(end), c = mark(CELL))
}
pub fn stats(items: &[(String, String)]) -> String {
    if items.is_empty() {
        return String::new();
    }
    let c = mark(CELL);
    items.iter().take(5).fold(mark(STATS).to_string(), |line, (value, label)| line + &format!("{c}{}{c}{}", part(value), part(label)))
}
/// "+3 more", under what was cut.
pub fn more(mut lines: Vec<String>, all: usize) -> String {
    let most = ROWS.min(lines.len());
    if all > most {
        lines.truncate(most);
        lines.push(format!("+{} more", all - most));
    }
    lines.join("\n")
}

/// One line, without the marks that start rows, cells and bars.
fn part(text: &str) -> String {
    without(&without(text, ROW..=CELL + 1), METER..=STATS).replace('\n', " ")
}
fn without(text: &str, marks: std::ops::RangeInclusive<u32>) -> String {
    text.chars().filter(|c| number(*c).is_none_or(|n| !marks.contains(&n))).collect()
}

/// The text as it reads, without any mark. For titles, notifications, and wherever there is no colour.
pub fn plain(text: &str) -> String {
    if !text.chars().any(|c| number(c).is_some()) {
        return text.into();
    }
    let line = |l: Line| match l {
        Line::Text(p) | Line::Even(p) => words(&p),
        Line::Row { cells, .. } | Line::Bar(cells) => {
            cells.iter().map(|c| words(c)).filter(|c| !c.is_empty()).collect::<Vec<_>>().join("  ")
        }
    };
    lines(text).into_iter().map(line).collect::<Vec<_>>().join("\n")
}

/// A piece of a line with the same look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Piece {
    pub text: String,
    /// Empty: as the text around it.
    pub tone: &'static str,
    pub bold: bool,
}
impl Piece {
    pub fn new(text: impl Into<String>, tone: &'static str, bold: bool) -> Piece {
        Piece { text: text.into(), tone, bold }
    }
    pub fn json(&self) -> Value {
        match (self.tone, self.bold) {
            ("", false) => self.text.as_str().into(),
            ("", true) => json!({ "text": self.text, "bold": true }),
            (tone, bold) => json!({ "text": self.text, "tone": tone, "bold": bold }),
        }
    }
}
fn words(pieces: &[Piece]) -> String {
    pieces.iter().map(|p| p.text.as_str()).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Text(Vec<Piece>),
    /// Of a table. The first can name the columns.
    Row {
        head: bool,
        cells: Vec<Vec<Piece>>,
    },
    /// One of several bars that stand below each other: its name, the bar, and what is written behind it. The letters of the window have different
    /// widths, so only columns make them start in the same place.
    Bar(Vec<Vec<Piece>>),
    /// Letters of the same width, as the plugin has asked for: its columns are made with spaces.
    Even(Vec<Piece>),
}

impl Line {
    /// The same without columns: a line of text.
    pub fn flat(self) -> Line {
        match self {
            Line::Even(p) => Line::Text(p),
            Line::Bar(cells) => {
                let cells: Vec<_> = cells.into_iter().filter(|c| !c.is_empty()).collect();
                Line::Text(cells.join(&Piece::new("  ", "", false)))
            }
            l => l,
        }
    }
}

/// What a text looks like, line by line. Styles that go over the end of a line go on in the next.
pub fn lines(text: &str) -> Vec<Line> {
    let mut look = Look::default();
    let raw: Vec<&str> = text.split('\n').collect();
    let bar = |at: Option<usize>| at.and_then(|i| raw.get(i)).is_some_and(|l| l.starts_with(mark(METER)));
    raw.iter().enumerate().map(|(i, l)| line(l, bar(i.checked_sub(1)) || bar(Some(i + 1)), &mut look)).collect()
}

/// The links in a text: what each one says, and where it leads.
pub fn links(text: &str) -> Vec<(String, String)> {
    let mut found = vec![];
    for part in text.split(mark(LINK)).skip(1) {
        let Some((url, rest)) = part.split_once(mark(LINK_TEXT)) else { continue };
        let said = without(rest.split(mark(LINK_END)).next().unwrap_or_default(), 0..=LAST);
        found.push((said, without(url, 0..=LAST)));
    }
    found
}

#[derive(Default)]
struct Look {
    bold: u32,
    tones: Vec<&'static str>,
}

/// `beside`: the line before or after it is a bar.
fn line(text: &str, beside: bool, look: &mut Look) -> Line {
    let Some(first) = text.chars().next() else { return Line::Text(vec![]) };
    let rest = &text[first.len_utf8()..];
    let cells = |look: &mut Look| rest.split([mark(CELL), mark(CELL + 1)]).skip(1).map(|c| pieces(c, look)).collect::<Vec<_>>();
    match number(first) {
        Some(n @ (ROW | HEAD)) => Line::Row { head: n == HEAD, cells: cells(look) },
        Some(METER) => {
            let mut numbers = rest.split(mark(CELL)).next().unwrap_or_default().split(',');
            let mut next = || numbers.next().and_then(|n| n.parse::<f64>().ok()).unwrap_or(0.0).clamp(0.0, 1.0);
            let place = |n: f64| (n * WIDE as f64).round() as usize;
            let (from, to) = (place(next()), place(next()));
            let tone = numbers.next().and_then(|c| tone("", c).ok()).unwrap_or("accent");
            let mut texts = cells(look).into_iter();
            let (mut all, end) = (texts.next().unwrap_or_default(), texts.next().unwrap_or_default());
            // Something is there, so something shows.
            let to = to.max(from + (to == from && from < WIDE && from > 0) as usize);
            let bar = [("░", from, "dim"), ("█", to - from, tone), ("░", WIDE - to, "dim")];
            let bar = bar.into_iter().filter(|b| b.1 > 0).map(|(sign, n, tone)| Piece::new(sign.repeat(n), tone, false));
            if beside {
                return Line::Bar(vec![all, bar.collect(), end]);
            }
            let gap = |there: bool| there.then(|| Piece::new("  ", "", false));
            all.extend(gap(!all.is_empty()));
            all.extend(bar.chain(gap(!end.is_empty())));
            all.extend(end);
            Line::Text(all)
        }
        Some(STATS) => {
            let mut all = vec![];
            for (i, pair) in cells(look).chunks(2).enumerate() {
                all.push(Piece::new(if i > 0 { "    " } else { "" }, "", false));
                all.extend(pair[0].iter().cloned().map(|p| Piece { bold: true, ..p }));
                if let Some(label) = pair.get(1).filter(|l| !l.is_empty()) {
                    all.push(Piece::new(format!(" {}", words(label)), "dim", false));
                }
            }
            Line::Text(all.into_iter().filter(|p| !p.text.is_empty()).collect())
        }
        Some(n) if n == ITEM || n == ITEM + 1 => {
            let numbered = rest.split_once(". ").is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
            let start = if numbered { "" } else { "• " };
            let mut all = vec![Piece::new(start, "dim", false)];
            all.extend(pieces(rest, look));
            Line::Text(all.into_iter().filter(|p| !p.text.is_empty()).collect())
        }
        _ => Line::Text(pieces(text, look)),
    }
}

fn pieces(text: &str, look: &mut Look) -> Vec<Piece> {
    let mut all: Vec<Piece> = vec![];
    let mut address = false;
    for c in text.chars() {
        match number(c) {
            None if address => {}
            None => {
                let (tone, bold) = (look.tones.last().copied().unwrap_or_default(), look.bold > 0);
                match all.last_mut() {
                    Some(p) if p.tone == tone && p.bold == bold => p.text.push(c),
                    _ => all.push(Piece::new(c, tone, bold)),
                }
            }
            Some(0) => look.bold += 1,
            Some(1) => look.bold = look.bold.saturating_sub(1),
            Some(LINK) => address = true,
            Some(LINK_TEXT) => {
                address = false;
                look.tones.push("accent");
            }
            Some(LINK_END | COLOR_END) => drop(look.tones.pop()),
            // Nobody nests a thousand colours, so this only stops a mistake that grows without end.
            Some(n) if (COLOR..COLOR + COLORS.len() as u32).contains(&n) && look.tones.len() < 100 => {
                look.tones.push(COLORS[(n - COLOR) as usize].1);
            }
            Some(_) => {}
        }
    }
    all
}

/// Markdown as `md.log` takes it: bold, code, links, headings, lists and code between ```. The rest stays as it is written.
pub fn markdown(text: &str) -> String {
    let (mut out, mut code): (Vec<String>, bool) = (vec![], false);
    for l in without(text, 0..=LAST).lines() {
        if l.trim_start().starts_with("```") {
            code = !code;
            continue;
        }
        let t = l.trim_start();
        let deep = &l[..l.len() - t.len()];
        let heading = t.trim_start_matches('#');
        let bullet = ["- ", "* ", "+ "].iter().find_map(|b| t.strip_prefix(b));
        out.push(if code {
            l.into()
        } else if heading.len() < t.len() && heading.starts_with(' ') {
            style("bold", &inline(heading.trim())).unwrap_or_default()
        } else if let Some(item) = bullet {
            if deep.is_empty() { mark(ITEM).to_string() + &inline(item) } else { format!("{deep}• {}", inline(item)) }
        } else {
            deep.to_string() + &inline(t)
        });
    }
    out.join("\n")
}

fn inline(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(['*', '_', '`', '[', '\\']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        // “snake_case” isn't slanted.
        let inside = word(out.chars().next_back());
        let between = |sign: &str| {
            let body = rest.strip_prefix(sign)?;
            let end = body.find(sign).filter(|e| *e > 0 && !body.starts_with(' '))?;
            Some((&body[..end], &body[end + sign.len()..]))
        };
        if let Some(c) = rest.strip_prefix('\\').and_then(|r| r.chars().next()).filter(char::is_ascii_punctuation) {
            out.push(c);
            rest = &rest[1 + c.len_utf8()..];
        } else if let Some((body, after)) = between("**").or_else(|| between("__").filter(|_| !inside)) {
            out += &style("bold", &inline(body)).unwrap_or_default();
            rest = after;
        } else if let Some((body, after)) = between("`") {
            out += &style("code", body).unwrap_or_default();
            rest = after;
        } else if let Some((body, after)) = between("*").or_else(|| between("_").filter(|(_, a)| !inside && !word(a.chars().next()))) {
            out += &style("italic", &inline(body)).unwrap_or_default();
            rest = after;
        } else if let Some((said, after)) = rest.strip_prefix('[').and_then(|r| r.split_once("]("))
            && let Some((url, after)) = after.split_once(')')
            && !said.contains(['[', '\n'])
        {
            out += &link(&said.replace(['*', '`'], ""), url.split(' ').next().unwrap_or_default());
            rest = after;
        } else {
            let c = rest.chars().next().unwrap_or(' ');
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out + rest
}

pub fn escape(text: &str) -> String {
    let sign = |c: char| r"\`*_[]()#+-!>|~".contains(c);
    text.chars().flat_map(|c| [sign(c).then_some('\\'), Some(c)]).flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str) -> String {
        let piece = |p: &Piece| match (p.tone, p.bold) {
            ("", false) => p.text.clone(),
            (tone, bold) => format!("<{tone}{}:{}>", if bold { "!" } else { "" }, p.text),
        };
        let line = |l: Line| match l {
            Line::Text(p) | Line::Even(p) => p.iter().map(piece).collect::<String>(),
            Line::Bar(cells) => cells.iter().map(|c| c.iter().map(piece).collect::<String>()).collect::<Vec<_>>().join(" / "),
            Line::Row { head, cells } => {
                (if head { "#|" } else { "|" }).to_string()
                    + &cells.iter().map(|c| c.iter().map(piece).collect::<String>()).collect::<Vec<_>>().join("|")
            }
        };
        lines(text).into_iter().map(line).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn styles_live_in_the_text() {
        let bold = style("bold", "big").unwrap();
        let text = format!("a {} and {}", bold, color("", "bad", &format!("red {bold} red")).unwrap());
        assert_eq!(shown(&text), "a <!:big> and <error:red ><error!:big><error: red>");
        assert_eq!(plain(&text), "a big and red big red");
        assert_eq!(shown(&tag("warn", "due\ntoday").unwrap()), "<warn:due today>");
        assert!(color("fmt.color", "pink", "x").unwrap_err().contains("accent, link, info"));
        assert_eq!(plain(&list(&["one".into(), "two".into()], true)), "1. one\n2. two");
        assert_eq!(shown(&list(&["one".into()], false)), "<dim:• >one");
        let l = format!("see {}", link(&format!("the {bold} page"), "https://example.org/a b"));
        assert_eq!((plain(&l).as_str(), links(&l)), ("see the big page", vec![("the big page".into(), "https://example.org/ab".into())]));
    }

    #[test]
    fn tables_bars_and_numbers() {
        let rows = vec![vec!["Name".into(), "Days".into()], vec!["Plants\nand trees".into(), color("", "good", "3").unwrap()]];
        assert_eq!(shown(&table(&rows, true)), "#|Name|Days\n|Plants and trees|<good:3>");
        assert_eq!(plain(&table(&rows, true)), "Name  Days\nPlants and trees  3");
        let many = vec![vec!["x".to_string()]; 53];
        assert!(table(&many, false).ends_with("\n+3 more"));
        let bars = [meter(0.0, 0.5, "", "Mon", "4 h"), meter(0.0, 1.0, "warn", "Sunday", "8 h")].join("\n");
        let half = "█".repeat(12);
        assert_eq!(shown(&bars), format!("Mon / <accent:{half}><dim:{}> / 4 h\nSunday / <warn:{half}{half}> / 8 h", "░".repeat(12)));
        assert_eq!(
            shown(&format!("Sleep\n{}", meter(0.0, 1.0, "warn", "Sunday", "8 h"))),
            format!("Sleep\nSunday  <warn:{half}{half}>  8 h")
        );
        assert_eq!(plain(&meter(0.25, 0.75, "", "", "")), format!("{}{half}{}", "░".repeat(6), "░".repeat(6)));
        assert_eq!(shown(&stats(&[("12".into(), "days".into()), ("3".into(), "".into())])), "<!:12><dim: days>    <!:3>");
        // Numbers that are none.
        assert_eq!(plain(&meter(f64::NAN, f64::INFINITY, "x", "", "")).chars().count(), WIDE);
        for odd in [
            mark(METER).to_string(),
            format!("{}1,2,3,4", mark(METER)),
            format!("{}a", mark(LINK)),
            mark(STATS).to_string(),
            mark(ROW).to_string(),
        ] {
            lines(&odd);
            plain(&odd);
            links(&odd);
        }
    }

    #[test]
    fn markdown_becomes_the_same_styles() {
        let text = "# Title\nSome **bold** and `code`, snake_case and 2 * 3.\n- one\n- [two](https://example.org \"x\")\n```\n**not**\n```";
        assert_eq!(
            shown(&markdown(text)),
            "<!:Title>\nSome <!:bold> and code, snake_case and 2 * 3.\n<dim:• >one\n<dim:• ><accent:two>\n**not**"
        );
        assert_eq!(plain(&markdown(&escape("a *b* [c](d) \\ é"))), "a *b* [c](d) \\ é");
        for odd in ["**", "*", "[", "[a](", "`", "\\", "__", "***a", "[a](b", "é*é", "* ", "#"] {
            markdown(odd);
        }
    }
}
