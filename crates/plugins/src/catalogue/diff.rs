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
/// A longer line goes on in the next one, so that nothing hides far to the right.
const WIDTH: usize = 160;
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
    for c in line.chars() {
        if width >= WIDTH {
            out.push(std::mem::replace(&mut seen, format!("{sign}  … ")));
            width = 0;
        }
        width += 1;
        match c {
            '\t' => seen.push_str("    "),
            ' '..='~' => seen.push(c),
            _ if clean(c.encode_utf8(&mut [0; 4])).is_empty() => seen.push_str(&format!("‹U+{:04X}›", c as u32)),
            _ => seen.push(c),
        }
    }
    out.push(seen);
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
        assert!(lines.iter().all(|l| l.chars().count() < WIDTH * 2) && all.starts_with("@@ line 1+"));
    }

    /// Two files that have nothing in common, as large as they can be.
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
