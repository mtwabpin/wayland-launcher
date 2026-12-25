//! The syntax of the prompt.
//!
//! - The first word is a command, or an alias that stands for a longer line. An alias can use others, but never itself.
//! - `a | b` gives the text of `a` to `b`. `a && b` runs `b` if `a` worked. Both signs only count as a word of their own, so that
//!   "AT&T" and web addresses need no quotes.
//! - "double" quotes keep spaces and signs together anywhere, 'single' ones only at the start of a word, so that "don't" needs none.
//!   A backslash takes the meaning from the next sign.
//! - A command that starts with "$" is a shell line and goes on to the end, with its own pipes and quotes.

struct Word {
    start: usize,
    end: usize,
    text: String,
    /// Without quotes and backslashes.
    plain: bool,
}

/// The next word from the byte position `from` on.
fn word(text: &str, from: usize) -> Result<Option<Word>, String> {
    let Some(start) = text[from..].find(|c: char| !c.is_whitespace()).map(|i| from + i) else { return Ok(None) };
    let mut word = Word { start, end: text.len(), text: String::new(), plain: true };
    let mut quote: Option<(char, usize)> = None;
    let mut chars = text[start..].char_indices().map(|(i, c)| (start + i, c)).peekable();
    while let Some((at, c)) = chars.next() {
        let next = chars.peek().map(|n| n.1);
        match (quote, c) {
            (Some((q, _)), c) if c == q => quote = None,
            (Some(('"', _)), '\\') if matches!(next, Some('"' | '\\')) => word.text.extend(chars.next().map(|n| n.1)),
            (Some(_), c) => word.text.push(c),
            (None, c) if c.is_whitespace() => {
                word.end = at;
                break;
            }
            (None, '"') => quote = Some((c, at)),
            (None, '\'') if at == start => quote = Some((c, at)),
            (None, '\\') if next.is_some_and(|n| n.is_whitespace() || "\"'\\|&$".contains(n)) => {
                word.text.extend(chars.next().map(|n| n.1))
            }
            (None, c) => {
                word.text.push(c);
                continue;
            }
        }
        word.plain = false;
    }
    match quote {
        Some((q, at)) => Err(format!(
            "the quote {q} before “{}” is never closed. A backslash before it makes it an ordinary sign",
            short(&text[at + 1..])
        )),
        None => Ok(Some(word)),
    }
}

fn short(text: &str) -> String {
    let mut out: String = text.chars().take(20).collect();
    if out.len() < text.len() {
        out.push('…');
    }
    out
}

/// The first word as it is written, and the untouched rest without the space between them.
pub fn first_word(text: &str) -> (&str, &str) {
    let text = text.trim();
    let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    (word, rest.trim_start())
}

pub fn words(text: &str) -> Result<Vec<String>, String> {
    let (mut out, mut at) = (vec![], 0);
    while let Some(w) = word(text, at)? {
        at = w.end;
        out.push(w.text);
    }
    Ok(out)
}

/// The commands of a line: groups joined by `&&`, each one or more commands joined by `|`. None of them is empty.
pub fn pipes(text: &str) -> Result<Vec<Vec<&str>>, String> {
    let (mut out, mut at) = (vec![vec![]], 0);
    // Where the present command starts, once it has.
    let mut start: Option<usize> = None;
    let mut last = 0;
    let mut sign = String::new();
    while let Some(w) = word(text, at)? {
        at = w.end;
        if w.plain && (w.text == "|" || w.text == "&&") {
            let Some(s) = start.take() else {
                return Err(match sign.as_str() {
                    "" => format!("there is no command before “{}”", w.text),
                    before => format!("there is no command between “{before}” and “{}”", w.text),
                });
            };
            out.last_mut().unwrap().push(&text[s..last]);
            if w.text == "&&" {
                out.push(vec![]);
            }
            sign = w.text;
        } else {
            if start.is_none() && text[w.start..].starts_with('$') {
                out.last_mut().unwrap().push(text[w.start..].trim_end());
                return Ok(out);
            }
            start.get_or_insert(w.start);
            last = w.end;
        }
    }
    match start {
        Some(s) => out.last_mut().unwrap().push(&text[s..last]),
        None if sign.is_empty() => return Err("there is nothing to run".into()),
        None => return Err(format!("there is no command after the last “{sign}”")),
    }
    Ok(out)
}

/// Whether an alias can have this name and stand for this line.
pub fn alias(name: &str, line: &str) -> Result<(), String> {
    if name.is_empty() || name.starts_with('$') || name.contains(|c: char| c.is_whitespace() || "\"'\\|&=".contains(c)) {
        return Err(format!("“{name}” can't be the name of an alias: use one word without $ = | & \\ and quotes"));
    }
    let line = line.trim();
    if first_word(line).0 == name && first_word(line).1.is_empty() {
        return Err(format!("the alias “{name}” stands for itself"));
    }
    pipes(line).map(drop).map_err(|e| format!("the line of “{name}” doesn't work: {e}"))
}

/// The name that was probably meant.
pub fn closest<'a>(name: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let allowed = match name.chars().count() {
        0..=2 => 0,
        3..=5 => 1,
        _ => 2,
    };
    known.into_iter().map(|k| (distance(name, k), k)).filter(|(d, _)| (1..=allowed).contains(d)).min_by_key(|(d, _)| *d).map(|(_, k)| k)
}

/// How many letters to add, remove, change or swap to get from one to the other.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().take(40).collect(), b.chars().take(40).collect());
    let mut rows = vec![(0..=b.len()).collect::<Vec<_>>()];
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let change = rows[i - 1][j - 1] + (a[i - 1] != b[j - 1]) as usize;
            let mut best = change.min(rows[i - 1][j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            row.push(best);
        }
        rows.push(row);
    }
    rows[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes() {
        for (text, expected) in [
            ("", &[][..]),
            ("  a  b ", &["a", "b"]),
            (r#""a b" c"#, &["a b", "c"]),
            (r#"--name="a b"c '' 'x | y'"#, &["--name=a bc", "", "x | y"]),
            ("don't stop o'clock", &["don't", "stop", "o'clock"]),
            (r#"a\ b \| \"x C:\dir \d+ "\d \" \\" \\ end\"#, &["a b", "|", "\"x", "C:\\dir", "\\d+", "\\d \" \\", "\\", "end\\"]),
            ("ä\u{3000}ö\u{a0}ü", &["ä", "ö", "ü"]),
        ] {
            assert_eq!(words(text).unwrap(), expected, "{text}");
        }
        for (text, part) in [("say \"hello world, how are you", "“hello world, how are…”"), ("a 'b", "“b”"), ("\"", "“”")] {
            assert!(words(text).unwrap_err().contains(part), "{text}");
        }
    }

    #[test]
    fn signs() {
        let is = |text: &str, expected: &[&[&str]]| assert_eq!(pipes(text).unwrap(), expected, "{text}");
        is("a b", &[&["a b"]]);
        is(" a  1 | b && c|d | e&&f ", &[&["a  1", "b"], &["c|d", "e&&f"]]);
        is(r#"a "x | y" \| '&&' | b"#, &[&[r#"a "x | y" \| '&&'"#, "b"]]);
        is("a | $ grep 'x | wc && y ", &[&["a", "$ grep 'x | wc && y"]]);
        is("a $5 | b", &[&["a $5", "b"]]);
        for (text, part) in [
            ("", "nothing to run"),
            ("|", "before “|”"),
            ("a |", "after the last “|”"),
            ("a && ", "after the last “&&”"),
            ("a | | b", "between “|” and “|”"),
            ("a && | b", "between “&&” and “|”"),
            ("a | \"b", "never closed"),
        ] {
            let e = pipes(text).unwrap_err();
            assert!(e.contains(part), "{text}: {e}");
        }
    }

    #[test]
    fn random_text() {
        let pieces = ["a", " ", "|", "&&", "&", "\"", "'", "\\", "$", "é", "\u{3000}", "\u{1f600}", "\n", "\0", "word", "  ", "\u{301}"];
        let mut seed = 1u64;
        for _ in 0..200_000 {
            let mut text = String::new();
            loop {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let n = (seed >> 33) as usize % 20;
                match pieces.get(n) {
                    Some(p) => text.push_str(p),
                    None => break,
                }
            }
            if let Ok(groups) = pipes(&text) {
                // Nothing is lost, and what comes out can be read again.
                for command in groups.iter().flatten() {
                    assert!(!command.trim().is_empty() && text.contains(command), "{text:?}");
                    assert!(command.starts_with('$') || words(command).is_ok_and(|w| !w.is_empty()), "{text:?}");
                }
            }
            if let Ok(all) = words(&text) {
                // Quoted again, the words are the same.
                let quoted: Vec<String> = all.iter().map(|w| format!("\"{}\"", w.replace('\\', "\\\\").replace('"', "\\\""))).collect();
                assert_eq!(words(&quoted.join(" ")).unwrap(), all, "{text:?}");
            }
            let _ = first_word(&text);
        }
    }
}
