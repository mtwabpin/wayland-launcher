//! What an update changes, for the user to read before it runs.
use super::list::Files;
use launcher_core::entry::clean;
use similar::{ChangeTag, TextDiff};
use std::time::Duration;

/// Lines around a change.
const AROUND: usize = 3;
/// How much fits on a page: the window draws all of it for each frame.
const LINES: usize = 800;
const LETTERS: usize = 80_000;
/// A longer line goes on in the next one, so that nothing hides far to the right: about 92 letters fit beside each other in the window.
const WIDTH: usize = 80;
/// With hostile files a perfect result could take minutes. After this time it is a longer one, but still right.
const PATIENCE: Duration = Duration::from_millis(500);

pub struct Change {
    pub path: String,
    pub what: What,
    pub added: usize,
    pub removed: usize,
    /// As it is shown: "+", "-" or a space, then the line.
    pub lines: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    New,
    Gone,
    Changed,
}

pub fn changes(old: &Files, new: &Files) -> Vec<Change> {
    let mut paths: Vec<&String> = old.keys().chain(new.keys()).collect();
    paths.sort();
    paths.dedup();
    paths.into_iter().filter(|p| old.get(*p) != new.get(*p)).map(|p| change(p, old.get(p), new.get(p))).collect()
}

fn change(path: &str, old: Option<&String>, new: Option<&String>) -> Change {
    let what = match (old, new) {
        (None, _) => What::New,
        (_, None) => What::Gone,
        _ => What::Changed,
    };
    let empty = String::new();
    let diff = TextDiff::configure().timeout(PATIENCE).diff_lines(old.unwrap_or(&empty), new.unwrap_or(&empty));
    let mut c = Change { path: path.into(), what, added: 0, removed: 0, lines: vec![] };
    for group in diff.grouped_ops(AROUND) {
        if let Some(first) = group.first() {
            c.lines.push(format!("@@ line {}", first.new_range().start + 1));
        }
        for change in group.iter().flat_map(|op| diff.iter_changes(op)) {
            let sign = match change.tag() {
                ChangeTag::Insert => '+',
                ChangeTag::Delete => '-',
                ChangeTag::Equal => ' ',
            };
            c.added += usize::from(sign == '+');
            c.removed += usize::from(sign == '-');
            let line = change.value();
            show(sign, line.strip_suffix('\n').unwrap_or(line), &mut c.lines);
            if sign != ' ' && !line.ends_with('\n') {
                c.lines.push("  (no line break at the end)".into());
            }
        }
    }
    c
}

/// Nothing in it may look like something else than it is: signs that can't be seen, or that turn the direction of the text, get their
/// number.
fn show(sign: char, line: &str, out: &mut Vec<String>) {
    let mut seen = String::from(sign);
    let mut width = 0;
    let words = line.split_inclusive(|c: char| !c.is_alphanumeric());
    let letters = words.flat_map(|w| {
        let latin = w.contains(|c: char| c.is_ascii_alphabetic()); // Once: a word can be as long as the file.
        w.chars().map(move |c| (c, latin && is_twin(c)))
    });
    for (c, mixed) in letters {
        let shown = match c {
            '\t' => "    ".into(),
            ' '..='~' => c.to_string(),
            _ if mixed || looks_empty(c) || is_huge(c) || clean(c.encode_utf8(&mut [0; 4])).is_empty() => format!("‹U+{:04X}›", c as u32),
            _ => c.to_string(),
        };
        let more: usize = shown.chars().map(|c| if is_wide(c) { 2 } else { 1 }).sum();
        if width + more > WIDTH {
            out.push(std::mem::replace(&mut seen, format!("{sign}  … ")));
            width = 0;
        }
        width += more;
        seen.push_str(&shown);
    }
    out.push(seen);
}

/// Other spaces, and letters that are drawn as nothing.
fn looks_empty(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{2800}' | '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}' | '\u{1d159}')
}
/// Greek and Cyrillic. Many of these letters look like Latin ones, so beside those in one word they get their number too. A word that has only such
/// letters is one of another language.
fn is_twin(c: char) -> bool {
    matches!(c, '\u{370}'..='\u{52f}')
}
/// Single signs as wide as a word: whole Arabic phrases, very long dashes, cuneiform.
fn is_huge(c: char) -> bool {
    matches!(c, '\u{fdf0}'..='\u{fdff}' | '\u{2e3a}' | '\u{2e3b}' | '\u{12000}'..='\u{1254f}')
}
/// Perhaps twice as wide as a Latin letter. Which ones are depends on the fonts, so it is everything after Latin, Greek and Cyrillic, but not our
/// own marks. A line that goes on too early hides nothing.
fn is_wide(c: char) -> bool {
    c > '\u{52f}' && !matches!(c, '‹' | '›' | '…')
}

/// Cut into parts that fit on one page each: the names of files with their lines.
pub fn parts(changes: &[Change]) -> Vec<Vec<(String, String)>> {
    let mut all: Vec<Vec<(String, String)>> = vec![vec![]];
    let (mut lines, mut letters) = (0, 0);
    for c in changes {
        let mut fresh = true;
        for line in &c.lines {
            let more = line.chars().count() + 1;
            if lines + 1 > LINES || letters + more > LETTERS {
                all.push(vec![]);
                (lines, letters, fresh) = (0, 0, true);
            }
            (lines, letters) = (lines + 1, letters + more);
            let part = all.last_mut().expect("there is always one");
            if std::mem::take(&mut fresh) {
                part.push((c.path.clone(), String::new()));
            }
            let text = &mut part.last_mut().expect("just added").1;
            text.push_str(line);
            text.push('\n');
        }
    }
    all.retain(|part| !part.is_empty());
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn files(all: &[(&str, &str)]) -> Files {
        all.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect()
    }

    #[test]
    fn what_changes() {
        let old = files(&[("a.lua", "1\n2\n3\n4\n5\n6\n7\n8\n9\n"), ("b.lua", "same\n"), ("c.lua", "gone\n")]);
        let new = files(&[("a.lua", "1\n2\n3\n4\nfive\n6\n7\n8\n9\n"), ("b.lua", "same\n"), ("d.lua", "new")]);
        let all = changes(&old, &new);
        let said: Vec<_> = all.iter().map(|c| (c.path.as_str(), c.what, c.added, c.removed)).collect();
        assert_eq!(said, [("a.lua", What::Changed, 1, 1), ("c.lua", What::Gone, 0, 1), ("d.lua", What::New, 1, 0)]);
        assert_eq!(all[0].lines, ["@@ line 2", " 2", " 3", " 4", "-5", "+five", " 6", " 7", " 8"]);
        assert_eq!(all[2].lines, ["@@ line 1", "+new", "  (no line break at the end)"]);
        assert!(changes(&old, &old).is_empty() && parts(&[]).is_empty());
    }

    #[test]
    fn nothing_hides() {
        let evil = format!("a = 1 -- \u{202e}x\u{2066} \u{200b}\r{}os.exit()\n", " ".repeat(500));
        let lines = changes(&Files::new(), &files(&[("a.lua", &evil)])).remove(0).lines;
        let all = lines.concat();
        for sign in ["‹U+202E›", "‹U+2066›", "‹U+200B›", "‹U+000D›", "os.exit()"] {
            assert!(all.contains(sign), "{sign}: {lines:?}");
        }
        assert!(all.starts_with("@@ line 1+"));
        // However it is written, nothing stands so far to the right that the window doesn't show it.
        let seen = [" ", "\t", "長", "ж ", "\u{102a}"];
        let by_number = ["ж", "\u{200b}", "\u{e0041}", "\u{a0}", "\u{2800}", "\u{3000}", "\u{fdfd}", "\u{2e3b}", "\u{1242b}"];
        for before in seen.into_iter().chain(by_number) {
            let text = format!("{}evil()\n", before.repeat(400));
            let lines = changes(&Files::new(), &files(&[("a.lua", &text)])).remove(0).lines;
            let width = |l: &String| l.chars().map(|c| if c <= '\u{52f}' || "‹›…".contains(c) { 1 } else { 2 }).sum::<usize>();
            assert!(lines.iter().map(width).max() <= Some(90) && lines.last().unwrap().contains("evil()"), "{before:?} {lines:?}");
            assert_eq!(lines.concat().contains("‹U+"), by_number.contains(&before), "{before:?}");
        }
    }
    /// A name with one Cyrillic letter in it would look like the real one.
    #[test]
    fn letters_that_look_like_others() {
        let text = "get('p\u{430}ypal.example')\nlocal \u{441}ount, c\u{3bf}st = 1\n-- Привет, мир: αβγ 5 naïve Ärger\n";
        let lines = changes(&Files::new(), &files(&[("a.lua", text)])).remove(0).lines;
        assert_eq!(
            lines[1..],
            ["+get('p‹U+0430›ypal.example')", "+local ‹U+0441›ount, c‹U+03BF›st = 1", "+-- Привет, мир: αβγ 5 naïve Ärger"]
        );
        let start = Instant::now();
        for word in ["\u{430}".repeat(400_000), format!("{}a", "\u{430}".repeat(400_000))] {
            changes(&Files::new(), &files(&[("a.lua", &word)]));
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    }

    #[test]
    fn a_large_change() {
        let text = |word: &str| (0..60_000).map(|i| format!("{word}{}\n", i * 7 % 1000)).collect::<String>();
        let start = Instant::now();
        let all = changes(&files(&[("a.lua", &text("a"))]), &files(&[("a.lua", &text("b"))]));
        assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
        assert_eq!((all[0].added, all[0].removed), (60_000, 60_000));
        let parts = parts(&all);
        assert_eq!(parts.iter().flatten().map(|(_, t)| t.lines().count()).sum::<usize>(), all[0].lines.len());
        assert!(parts.iter().all(|p| p.iter().map(|(_, t)| t.lines().count()).sum::<usize>() <= LINES));
    }
}
