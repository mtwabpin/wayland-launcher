//! What the preprocessor of GLSL does, so that the check of a shader sees exactly what the driver gets: no macro can hide anything from it.
use crate::tokens::{Token, is_name, tokens};
use std::collections::HashMap;
use std::rc::Rc;

/// A few lines of macros can grow to gigabytes. This is many times more than a real shader has.
const MOST: usize = 400_000;
/// Macros inside macros, and brackets inside brackets.
const DEEP: usize = 64;

#[derive(Clone, Debug)]
pub struct Word<'a> {
    pub text: &'a str,
    pub line: usize,
    /// Where it stands in its line. None for what a macro has made.
    column: Option<usize>,
    from: Option<Rc<Origin<'a>>>,
}

/// The macros a word comes from. They don't work in it again, so that every macro ends.
#[derive(Debug)]
struct Origin<'a> {
    name: &'a str,
    next: Option<Rc<Origin<'a>>>,
    deep: usize,
}

impl Word<'_> {
    /// A line for the driver itself, such as `#extension`.
    pub fn is_directive(&self) -> bool {
        self.text.len() > 2 && self.text.starts_with('#')
    }
}

/// The text with lines joined that end in a backslash, which can go through the middle of a word. And where each line began.
pub struct Joined {
    text: String,
    lines: Vec<usize>,
}

impl Joined {
    pub fn new(source: &str) -> Joined {
        // A `\r` alone ends a line as well.
        let source = source.replace("\r\n", "\n").replace('\r', "\n");
        let (mut text, mut lines) = (String::with_capacity(source.len()), vec![]);
        for line in source.split_inclusive('\n') {
            lines.push(text.len());
            text += line.strip_suffix("\\\n").unwrap_or(line);
        }
        Joined { text, lines }
    }

    fn line(&self, at: usize) -> usize {
        self.lines.partition_point(|l| *l <= at).max(1)
    }

    fn word<'a>(&'a self, t: &Token<'a>) -> Word<'a> {
        let line = self.line(t.at);
        Word { text: t.text, line, column: Some(t.at - self.lines[line - 1]), from: None }
    }

    /// All words of the shader, with its macros and `#if`s done. `given` are macros that are there before the first line.
    pub fn words<'a>(&'a self, given: &[(&'a str, &'a str)]) -> Result<Vec<Word<'a>>, String> {
        let mut p = Preprocessor { macros: HashMap::new(), made: 0 };
        for &(name, body) in given {
            p.macros.insert(name, Macro { parameters: None, body: tokens(body).iter().map(|t| t.text).collect() });
        }
        for (name, value) in [("GL_ES", "1"), ("GL_FRAGMENT_PRECISION_HIGH", "1"), ("__VERSION__", "300")] {
            p.macros.insert(name, Macro { parameters: None, body: vec![value] });
        }
        let all = tokens(&self.text);
        let (mut out, mut code) = (vec![], vec![]);
        // For each open `#if`: whether its text counts, and whether one of its parts did already.
        let mut open: Vec<(bool, bool)> = vec![];
        let mut i = 0;
        while i < all.len() {
            let on = open.iter().all(|o| o.0);
            if all[i].directive == 0 {
                if on {
                    code.push(self.word(&all[i]));
                }
                i += 1;
                continue;
            }
            let end = all[i..].iter().position(|t| t.directive != all[i].directive).map_or(all.len(), |n| i + n);
            let line = &all[i..end];
            i = end;
            p.expand(std::mem::take(&mut code), &mut out, 0)?;
            let at = self.line(line[0].at);
            let odd = |why: &str| format!("line {at}: {why}");
            let Some(command) = line.get(1).map(|t| t.text) else { continue };
            let rest = &line[2..];
            let outside = open.iter().rev().skip(1).all(|o| o.0);
            match command {
                "if" | "ifdef" | "ifndef" => {
                    let yes = on
                        && match (command, rest) {
                            ("if", _) => p.is_true(rest).ok_or_else(|| odd("this #if can't be read"))?,
                            (_, [name, ..]) => p.macros.contains_key(name.text) == (command == "ifdef"),
                            _ => return Err(odd("there is no name here")),
                        };
                    open.push((yes, yes));
                }
                "elif" | "else" => {
                    let done = open.last().ok_or_else(|| odd("there is no #if before this"))?.1;
                    let yes = !done && outside && (command == "else" || p.is_true(rest).ok_or_else(|| odd("this #elif can't be read"))?);
                    *open.last_mut().unwrap() = (yes, done || yes);
                }
                "endif" => drop(open.pop().ok_or_else(|| odd("there is no #if before this"))?),
                _ if !on => {}
                "define" => p.define(rest).ok_or_else(|| odd("this #define can't be read"))?,
                "undef" => drop(rest.first().map(|name| p.macros.remove(name.text))),
                "version" | "extension" => {
                    // The driver gets this line as it is, so it must be one, and without a comment in it.
                    let last = line[line.len() - 1];
                    let text = &self.text[line[0].at..last.at + last.text.len()];
                    if !text.bytes().all(|c| matches!(c, b' '..=b'~' | b'\t')) || text.contains('/') {
                        return Err(odd("this line has something in it that doesn't belong there"));
                    }
                    out.push(Word { text, ..self.word(&line[0]) });
                }
                "line" | "pragma" => {}
                "error" => return Err(odd("the shader says it can't be used here (#error)")),
                _ => return Err(odd(&format!("#{} isn't known", command.escape_debug()))),
            }
        }
        if !open.is_empty() {
            return Err("an #if has no #endif".into());
        }
        p.expand(code, &mut out, 0)?;
        // What isn't GLSL could mean something else to the driver than here.
        let known =
            |w: &Word| w.is_directive() || w.text.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.+-/*%<>[](){}^|&~=!:;,?".contains(&c));
        match out.iter().find(|w| !known(w)) {
            Some(w) => Err(format!("line {}: “{}” isn't part of GLSL", w.line, w.text.escape_debug())),
            None => Ok(out),
        }
    }
}

struct Macro<'a> {
    parameters: Option<Vec<&'a str>>,
    body: Vec<&'a str>,
}

struct Preprocessor<'a> {
    macros: HashMap<&'a str, Macro<'a>>,
    made: usize,
}

impl<'a> Preprocessor<'a> {
    fn define(&mut self, words: &[Token<'a>]) -> Option<()> {
        let (name, mut body) = words.split_first().filter(|(n, _)| is_name(n.text) && n.text != "defined")?;
        let mut parameters = None;
        // The bracket of parameters touches the name.
        if body.first().is_some_and(|b| b.text == "(" && b.at == name.at + name.text.len()) {
            let end = body.iter().position(|t| t.text == ")")?;
            let list = &body[1..end];
            if !list.iter().enumerate().all(|(i, t)| if i % 2 == 0 { is_name(t.text) } else { t.text == "," })
                || (!list.is_empty() && list.len() % 2 == 0)
            {
                return None;
            }
            parameters = Some(list.iter().step_by(2).map(|t| t.text).collect());
            body = &body[end + 1..];
        }
        // To glue words together isn't part of GLSL ES.
        let body: Vec<_> = body.iter().map(|t| t.text).collect();
        (!body.iter().any(|t| t.starts_with('#'))).then(|| drop(self.macros.insert(name.text, Macro { parameters, body })))
    }

    /// Replaces macros until none is left.
    fn expand(&mut self, mut words: Vec<Word<'a>>, out: &mut Vec<Word<'a>>, deep: usize) -> Result<(), String> {
        words.reverse(); // The next one is at the end.
        while let Some(w) = words.pop() {
            let Some(m) = self.macros.get(w.text).filter(|_| !comes_from(&w, w.text)) else {
                out.push(w);
                continue;
            };
            let odd = |why: &str| format!("line {}: the macro {} {why}", w.line, w.text);
            let deeper = w.from.as_ref().map_or(1, |f| f.deep + 1);
            if deep > DEEP || deeper > DEEP {
                return Err(odd("has too many others inside"));
            }
            let from = |w: &Word<'a>, next| Word {
                from: Some(Rc::new(Origin { name: w.text, next, deep: deeper })),
                column: None,
                line: w.line,
                text: w.text,
            };
            let made = from(&w, w.from.clone());
            let mut body = vec![];
            match &m.parameters {
                None => body.extend(m.body.iter().map(|&text| Word { text, ..made.clone() })),
                Some(_) if words.last().is_none_or(|n| n.text != "(") => {
                    out.push(w);
                    continue;
                }
                Some(parameters) => {
                    let given = arguments(&mut words, parameters.len()).map_err(|why| odd(&why))?;
                    let (parameters, template) = (parameters.clone(), m.body.clone());
                    let mut ready = vec![];
                    for words in given {
                        let mut done = vec![];
                        self.expand(words, &mut done, deep + 1)?;
                        ready.push(done);
                    }
                    for text in template {
                        match parameters.iter().position(|p| *p == text) {
                            Some(p) => {
                                self.made += ready[p].len();
                                if self.made > MOST {
                                    return Err(odd("grows too big"));
                                }
                                for a in &ready[p] {
                                    let deep = a.from.as_ref().map_or(1, |f| f.deep + 1);
                                    let from = Some(Rc::new(Origin { name: w.text, next: a.from.clone(), deep }));
                                    body.push(Word { text: a.text, line: w.line, column: None, from });
                                }
                            }
                            None => body.push(Word { text, ..made.clone() }),
                        }
                    }
                }
            }
            self.made += body.len() + 1;
            if self.made > MOST {
                return Err(odd("grows too big"));
            }
            words.extend(body.into_iter().rev());
        }
        Ok(())
    }

    fn is_true(&mut self, words: &[Token<'a>]) -> Option<bool> {
        let (mut ready, mut i) = (vec![], 0);
        while i < words.len() {
            let mut text = words[i].text;
            if text == "defined" {
                let bracket = words.get(i + 1)?.text == "(";
                let name = words.get(i + 1 + bracket as usize)?.text;
                if bracket && words.get(i + 3)?.text != ")" {
                    return None;
                }
                text = if self.macros.contains_key(name) { "1" } else { "0" };
                i += if bracket { 3 } else { 1 };
            }
            ready.push(Word { text, line: 0, column: None, from: None });
            i += 1;
        }
        let mut out = vec![];
        self.expand(ready, &mut out, 0).ok()?;
        let mut sum = Sum { words: &out, at: 0 };
        let value = sum.value(0, 0)?;
        (sum.at == out.len()).then_some(value != 0)
    }
}

/// The values in the brackets behind the name of a macro, each a list of words. Takes them and both brackets off the end of `words`, where
/// the next word is the last one. The error is the end of a sentence about the macro.
fn arguments<'a>(words: &mut Vec<Word<'a>>, wanted: usize) -> Result<Vec<Vec<Word<'a>>>, String> {
    words.pop(); // The opening one.
    let (mut given, mut brackets) = (vec![vec![]], 0);
    loop {
        let next = words.pop().ok_or("has no closing bracket")?;
        match next.text {
            ")" if brackets == 0 => break,
            // A comma inside other brackets belongs to the value: `F((1, 2), 3)` has two.
            "," if brackets == 0 => {
                given.push(vec![]);
                continue;
            }
            "(" => brackets += 1,
            ")" => brackets -= 1,
            _ => {}
        }
        given.last_mut().unwrap().push(next);
    }
    // `F()` can mean no value or an empty one. The macro knows.
    if wanted == 0 && given.len() == 1 && given[0].is_empty() {
        given.clear();
    }
    if given.len() != wanted {
        return Err(format!("wants {wanted} values"));
    }
    Ok(given)
}

fn comes_from(w: &Word, name: &str) -> bool {
    std::iter::successors(w.from.as_deref(), |f| f.next.as_deref()).any(|f| f.name == name)
}

/// The whole numbers of an `#if`.
struct Sum<'w, 'a> {
    words: &'w [Word<'a>],
    at: usize,
}

impl Sum<'_, '_> {
    /// Up to a sign that binds no closer than `above`.
    fn value(&mut self, above: u8, deep: usize) -> Option<i64> {
        if deep > DEEP {
            return None;
        }
        let first = self.words.get(self.at)?.text;
        self.at += 1;
        let mut left = match first {
            "(" => {
                let v = self.value(0, deep + 1)?;
                self.at += 1;
                (self.words.get(self.at - 1)?.text == ")").then_some(v)?
            }
            "!" => (self.value(10, deep + 1)? == 0) as i64,
            "-" => self.value(10, deep + 1)?.checked_neg()?,
            "+" => self.value(10, deep + 1)?,
            "~" => !self.value(10, deep + 1)?,
            name if is_name(name) => 0,
            number => {
                let n = number.trim_end_matches(['u', 'U']);
                match n.strip_prefix("0x").or(n.strip_prefix("0X")) {
                    Some(hex) => i64::from_str_radix(hex, 16),
                    None => i64::from_str_radix(n, if n.starts_with('0') { 8 } else { 10 }),
                }
                .ok()?
            }
        };
        while let Some(sign) = self.words.get(self.at).map(|w| w.text) {
            let level = match sign {
                "||" => 1,
                "&&" => 2,
                "|" => 3,
                "^" => 4,
                "&" => 5,
                "==" | "!=" => 6,
                "<" | ">" | "<=" | ">=" => 7,
                "<<" | ">>" => 8,
                "+" | "-" => 9,
                "*" | "/" | "%" => 10,
                _ => break,
            };
            if level <= above {
                break;
            }
            self.at += 1;
            let right = self.value(level, deep + 1)?;
            let shift = u32::try_from(right).ok();
            left = match sign {
                "||" => (left != 0 || right != 0) as i64,
                "&&" => (left != 0 && right != 0) as i64,
                "|" => left | right,
                "^" => left ^ right,
                "&" => left & right,
                "==" => (left == right) as i64,
                "!=" => (left != right) as i64,
                "<" => (left < right) as i64,
                ">" => (left > right) as i64,
                "<=" => (left <= right) as i64,
                ">=" => (left >= right) as i64,
                "<<" => left.checked_shl(shift?)?,
                ">>" => left.checked_shr(shift?)?,
                "+" => left.checked_add(right)?,
                "-" => left.checked_sub(right)?,
                "*" => left.checked_mul(right)?,
                "/" => left.checked_div(right)?,
                _ => left.checked_rem(right)?,
            };
        }
        Some(left)
    }
}

/// Text again, each word in its line and mostly in its column, with `extra` text before some words. The extras are sorted by place.
pub fn write(words: &[Word], extra: &[(usize, String)]) -> String {
    let (mut out, mut line, mut column) = (String::new(), 1, 0);
    let mut extra = extra.iter().peekable();
    let mut put = |text: &str, l: usize, c: Option<usize>, touches: bool| {
        while line < l {
            out.push('\n');
            (line, column) = (line + 1, 0);
        }
        // Only what touched before may touch again: two words must not become one.
        let gap = c.map_or(1, |c| c.saturating_sub(column)).max(!(touches || column == 0) as usize);
        out.extend(std::iter::repeat_n(' ', gap));
        out.push_str(text);
        column += gap + text.len();
    };
    let mut before: Option<&Word> = None;
    for (i, w) in words.iter().enumerate() {
        while let Some((_, text)) = extra.next_if(|e| e.0 == i) {
            put(text, w.line, None, false);
            before = None;
        }
        let touches = before.is_some_and(|b| b.line == w.line && b.column.is_some_and(|c| Some(c + b.text.len()) == w.column));
        put(w.text, w.line, w.column, touches);
        before = Some(w);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(source: &str) -> Result<String, String> {
        Ok(write(&Joined::new(source).words(&[])?, &[]))
    }

    /// The same words in the same lines. The spaces may differ where a macro was.
    fn same(source: &str, want: &str) {
        let words = |s: String| s.split('\n').map(|l| tokens(l).iter().map(|t| t.text.to_string()).collect()).collect::<Vec<Vec<_>>>();
        assert_eq!(done(source).map(words), Ok(words(want.into())), "{source}");
    }

    #[test]
    fn leaves_everything_in_its_place() {
        for s in ["float a = b+c.x;\n\n  if (a>=1.) {\n    a -= .5; }", "#version 300 es\n#extension GL_EXT_x : enable\nint a;"] {
            assert_eq!(done(s).unwrap(), s);
        }
        assert_eq!(done("a /* b\n c */ d; // e\nf").unwrap(), "a\n      d;\nf");
    }

    #[test]
    fn macros() {
        same("#define N 4\n#define F(a,b) (a*b+N)\nx=F(N,F(1,(2,3)));\ny;", "\n\nx= ( 4 * ( 1 * (2,3) + 4 ) + 4 ) ;\ny;");
        same("#define G(x) x+1\n#define F G\nF(2); G;", "\n\n2 + 1 ; G;");
        same("#define f(x) x f(x)\nf(f(1))", "\n1 f ( 1 ) f ( 1 f ( 1 ) )");
        same("#define A B\n#define B A\nA B", "\n\nA B");
        same("#define N 1\n#undef N\nN\n#define E\nE x E;", "\n\nN\n\nx ;");
        same("#define TWICE(a, \\\n  b) a \\\n  b b\nTWICE(x,\n y) z", "\n\n\nx y y\n z");
        for bad in [
            "#define F(a) a\nF(1", "#define F(a) a\nF(1,2)", "#define F(a a)", "#define A b##c", "#define 1 2", "#define defined 1",
            "#what", "#error no",
        ] {
            assert!(done(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_word_cut_by_a_backslash() {
        same("whi\\\nle(true){}\nx", "while\n(true){}\nx");
        same("#define W whi\\\r\nle\nW", "\n\nwhile");
    }

    #[test]
    fn nothing_passes_that_only_the_driver_would_read() {
        same("a; // b\rc;\r\nd;", "a;\nc;\nd;");
        same("#pragma x\rwhile (true) {}\n#extension GL_X : enable\rb", "\nwhile (true) {}\n#extension GL_X : enable\nb");
        same("f\u{b}(\u{c}x)", "f(x)");
        for bad in ["é", "a # b", "a \\ b", "\"", "\0", "x\u{a0}y", "#extension GL_X /*\n*/ : enable", "#version 300 es \u{1} x"] {
            assert!(done(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn conditions() {
        let yes =
            |c: &str| done(&format!("#define N 3\n#define TWO(x) (x*2)\n#if {c}\nyes\n#else\nno\n#endif")).map(|s| s.trim().to_string());
        for c in [
            "N == 3 && !defined(X)", "defined N", "TWO(N) - 1 > 4", "1 + 2 * 3 == 7", "(1 + 2) * 3 == 9", "-1 < 0 || 0", "0x10 >> 2 == 4",
            "GL_ES", "1 - 1 - 1 == -1",
        ] {
            assert_eq!(yes(c), Ok("yes".into()), "{c}");
        }
        for c in ["0", "X", "N < 3", "!N", "defined(X) || N != 3", "010 == 10"] {
            assert_eq!(yes(c), Ok("no".into()), "{c}");
        }
        for c in ["", "1 +", "(1", "1 2", "1.5", "5 % 0", "1 / 0"] {
            assert!(yes(c).is_err(), "{c}");
        }
        same("#ifdef A\na\n#elif 1\nb\n#elif 1\nc\n#else\nd\n#endif", "\n\n\nb");
        same("#if 0\n#if 1\na\n#else\nb\n#endif\n#what\n#define N 1\n#endif\nN", "\n\n\n\n\n\n\n\n\nN");
        for bad in ["#if 1", "#endif", "#else", "#elif 1"] {
            assert!(done(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn what_grows_without_end_is_refused() {
        let mut doubling = "#define A0 x\n".to_string();
        (1..60).for_each(|i| doubling += &format!("#define A{i} A{0} A{0}\n", i - 1));
        assert!(done(&(doubling + "A59")).unwrap_err().contains("too"));
        let nested = format!("#define D(x) x x\n{}x{}", "D(".repeat(40), ")".repeat(40));
        assert!(done(&nested).unwrap_err().contains("too big"));
        let mut chain = String::new();
        (1..5000).for_each(|i| chain += &format!("#define C{i} C{}\n", i - 1));
        assert!(done(&(chain + "C4999")).is_err());
        assert!(done(&format!("#define D(x) x\n{}", "D(".repeat(100_000))).is_err());
        assert!(done(&format!("#if {}1", "(".repeat(100_000))).is_err());
    }
}
