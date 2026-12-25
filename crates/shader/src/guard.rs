//! Shaders that end, and soon. Nothing can stop one once the graphics card runs it: an endless loop freezes the whole desktop until the
//! driver gives up after ten seconds and resets the card. So each pixel has a budget. How much a piece of code does is counted here, in
//! steps: about one for each name and sign. Every loop, also a short one, asks before a turn and pays for all it does in that turn. When
//! the budget is spent, all loops of that pixel end.
use crate::preprocess::{Joined, Word, write};
use crate::tokens::{is_name, tokens, value};
use std::collections::{HashMap, HashSet};

/// Steps of one pixel. A heavy ray march takes about 100,000.
pub const BUDGET: u32 = 1 << 18;
/// Words of the whole shader when each call is replaced by what it calls and short loops by their turns, as drivers do. For each the compiler
/// of the driver takes 1.5 to 2.5 KB in our shaders, and up to 4 KB in the worst I could write: `tests/try.rs` in the wallpaper prints a
/// table. Our largest is `earth` with 83,000, all others have less than 20,000.
const SIZE: f64 = 100_000.0;
/// Loops that a driver may write out: up to this many turns, when they are small altogether, or when they use an array.
const SHORT: f64 = 65.0;
const WRITTEN_OUT: f64 = 2000.0;
/// Numbers in one variable, and in one that is `const`.
const NUMBERS: f64 = 1500.0;
const TABLE: f64 = 8000.0;
/// Loops and calls inside each other.
const DEEP: usize = 100;

#[derive(Debug)]
pub struct Guarded {
    pub text: String,
    /// Its words with every call written out.
    pub size: f64,
    /// The most steps one pixel can take.
    pub most: f64,
}

/// Declares the budget. Goes before the shader's own code.
pub fn prelude() -> String {
    format!("highp int _left={BUDGET};bool _go(highp int n){{_left=max(_left-n,0);return _left>0;}}")
}

/// Which loops may turn without asking. Whatever is chosen here: one whose turns can't be counted always asks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trust {
    /// None, so every loop asks. Whatever the launcher draws gets this: to trust a loop that seems short would cost less, but then a
    /// mistake in how this file reads a shader could freeze a desktop.
    NoLoop,
    /// Those that seem to end after so many steps, all their turns together. Only to measure what the budget costs.
    Short(f64),
    /// All whose turns can be counted, and no shader does too much. Only to compare with, for shaders that are tested.
    Countable,
}

impl Trust {
    /// Whether a loop needn't ask that takes so many steps, all its turns together.
    fn covers(self, steps: f64) -> bool {
        match self {
            Trust::NoLoop => false,
            Trust::Short(most) => steps <= most,
            Trust::Countable => true,
        }
    }
}

/// The source without macros and with the budget in its loops. Lines stay where they are.
pub fn guard(source: &str) -> Result<Guarded, String> {
    guard_with(source, Trust::NoLoop)
}

/// The same, but some loops may turn without asking.
pub fn guard_with(source: &str, trust: Trust) -> Result<Guarded, String> {
    let joined = Joined::new(source);
    let words = joined.words(&[])?;
    let c = count(&words, trust)?;
    Ok(Guarded { text: write(&words, &c.extra), size: c.size, most: c.most })
}

pub struct Counted {
    /// What has to go before which word. Sorted.
    pub extra: Vec<(usize, String)>,
    pub size: f64,
    pub most: f64,
}

/// The same for words. They must be all that the driver gets, apart from `prelude`.
pub fn count(words: &[Word], trust: Trust) -> Result<Counted, String> {
    if let Some(w) = words.iter().find(|w| matches!(w.text, "_left" | "_go")) {
        return Err(format!("line {}: the name {} is taken", w.line, w.text));
    }
    let code = Code::read(words)?;
    let (mut extra, mut all) = code.check(trust)?;
    let has_limit = trust != Trust::Countable;
    if all.steps > BUDGET as f64 && has_limit {
        (extra, all) = code.check(Trust::NoLoop)?;
    }
    // Numbers as large as 2^4096 come up here.
    let many = |n: f64| if n < 1e9 { format!("{n:.0}") } else { "over a billion".into() };
    if all.size > SIZE {
        return Err(format!("it is too large: {} words with every call written out, and {SIZE} are allowed", many(all.size)));
    }
    if all.steps > BUDGET as f64 && has_limit {
        return Err(format!("it does too much for one pixel: {} steps, and {BUDGET} are allowed", many(all.steps)));
    }
    let budget = if extra.is_empty() { 0.0 } else { BUDGET as f64 };
    extra.sort_by_key(|e| e.0);
    Ok(Counted { extra, size: all.size, most: all.steps + budget })
}

/// Reads the text for the driver once more, and knows nothing of what was done to it: each loop has to ask first, and only `prelude` may touch
/// the budget. So a mistake above ends in a message.
pub fn verify(text: &str) -> Result<(), String> {
    let joined = Joined::new(text);
    let words = joined.words(&[])?;
    let word = |i: usize| words.get(i).map_or("", |w| w.text);
    let ours = prelude();
    let ours = tokens(&ours).iter().filter(|t| t.text == "_left").count();
    if text.contains("#define") || words.iter().filter(|w| w.text == "_left").count() != ours {
        return Err("the budget can't be put into it".into());
    }
    for i in 0..words.len() {
        let condition = match word(i) {
            "while" => i + 2,
            "for" => {
                let mut deep = 0;
                let first = (i + 1..words.len()).find(|&k| {
                    deep += matches!(word(k), "(" | "{" | "[") as i32 - matches!(word(k), ")" | "}" | "]") as i32;
                    deep == 1 && word(k) == ";"
                });
                first.map_or(i, |k| k + 1)
            }
            _ => continue,
        };
        if word(i + 1) != "(" || word(condition) != "_go" || word(condition + 1) != "(" {
            return Err(format!("line {}: this loop can't be limited", words[i].line));
        }
    }
    Ok(())
}

/// How much a piece of code does, and how much of it there is.
#[derive(Clone, Copy, Default)]
struct Work {
    steps: f64,
    size: f64,
    /// Uses an array, or one part of a vector by its number.
    index: bool,
}

impl std::ops::AddAssign for Work {
    fn add_assign(&mut self, other: Work) {
        *self = Work { steps: self.steps + other.steps, size: self.size + other.size, index: self.index || other.index };
    }
}

impl Work {
    /// The worse one of two that can be meant.
    fn max(self, other: Work) -> Work {
        Work { steps: self.steps.max(other.steps), size: self.size.max(other.size), index: self.index || other.index }
    }
}

struct Function<'w> {
    name: &'w str,
    from: usize,
    end: usize,
}

/// A shader taken apart. Places are numbers of words.
struct Code<'w> {
    words: &'w [Word<'w>],
    /// The other end of each bracket, and the bracket around each word.
    pair: Vec<usize>,
    around: Vec<usize>,
    functions: Vec<Function<'w>>,
    named: HashMap<&'w str, Vec<usize>>,
    /// Functions that can be called before they are written.
    promised: HashSet<&'w str>,
    /// Functions that change what they are given.
    changing: HashSet<&'w str>,
    /// Numbers in one element and in all of a variable, for those that have more than four.
    sizes: HashMap<&'w str, (f64, f64)>,
    constants: HashMap<&'w str, f64>,
    /// Where an array is declared: the words it is worth. The compiler looks at each of its numbers together with each other one.
    arrays: HashMap<usize, f64>,
}

const NONE: usize = usize::MAX;

impl<'w> Code<'w> {
    fn read(words: &'w [Word<'w>]) -> Result<Code<'w>, String> {
        let (mut pair, mut around, mut open) = (vec![NONE; words.len()], vec![NONE; words.len()], vec![]);
        for (i, w) in words.iter().enumerate() {
            around[i] = open.last().copied().unwrap_or(NONE);
            match w.text {
                "(" | "[" | "{" => open.push(i),
                ")" | "]" | "}" => {
                    let start = open.pop().filter(|&o| matches!((words[o].text, w.text), ("(", ")") | ("[", "]") | ("{", "}")));
                    let start = start.ok_or_else(|| format!("line {}: this “{}” closes nothing", w.line, w.text))?;
                    (pair[start], pair[i], around[i]) = (i, start, around[start]);
                }
                _ => {}
            }
        }
        if let Some(&i) = open.last() {
            return Err(format!("line {}: this “{}” isn't closed", words[i].line, words[i].text));
        }
        let mut code = Code {
            words,
            pair,
            around,
            functions: vec![],
            named: HashMap::new(),
            promised: HashSet::new(),
            changing: HashSet::from(["modf"]),
            sizes: HashMap::new(),
            constants: HashMap::new(),
            arrays: HashMap::new(),
        };
        code.find_functions();
        code.find_constants();
        code.find_sizes()?;
        Ok(code)
    }

    fn text(&self, i: usize) -> &'w str {
        self.words.get(i).map_or("", |w| w.text)
    }

    fn before(&self, i: usize) -> &'w str {
        i.checked_sub(1).map_or("", |i| self.text(i))
    }

    /// The next word, or what comes after a pair of brackets.
    fn after(&self, i: usize) -> usize {
        if matches!(self.text(i), "(" | "[" | "{") { self.pair[i] + 1 } else { i + 1 }
    }

    /// The numbers in what a function of the shader gives back, if it is a matrix or a structure.
    fn returned(&self, name: &str) -> Option<f64> {
        let all = self.named.get(name)?.iter().map(|&f| self.before(self.functions[f].from));
        all.map(|t| numbers(t).unwrap_or(if t == "void" { 0.0 } else { 16.0 })).reduce(f64::max).filter(|n| *n > 4.0)
    }

    fn odd(&self, i: usize, why: &str) -> String {
        format!("line {}: {why}", self.words.get(i).or(self.words.last()).map_or(1, |w| w.line))
    }

    fn find_functions(&mut self) {
        let mut i = 0;
        while i < self.words.len() {
            let name = self.before(i);
            if self.text(i) == "(" && is_name(name) {
                let end = self.pair[i];
                if (i..end).any(|k| matches!(self.text(k), "out" | "inout")) {
                    self.changing.insert(name);
                }
                if self.text(end + 1) == "{" {
                    self.named.entry(name).or_default().push(self.functions.len());
                    self.functions.push(Function { name, from: i - 1, end: self.pair[end + 1] + 1 });
                    i = end + 1;
                } else {
                    self.promised.insert(name);
                }
            }
            i = self.after(i);
        }
    }

    /// `const int STEPS = 64;`, if no other variable has that name.
    fn find_constants(&mut self) {
        let mut found = HashMap::new();
        for i in 0..self.words.len() {
            if self.text(i) == "const" {
                let name = i + if matches!(self.text(i + 1), "highp" | "mediump" | "lowp") { 3 } else { 2 };
                if let ("=", Some(v), ";") = (self.text(name + 1), value(self.text(name + 2)), self.text(name + 3)) {
                    // The second one with a name spoils it, like any other below.
                    found.entry(self.text(name)).or_insert((name, v));
                }
            }
        }
        for i in 0..self.words.len() {
            if found.get(self.text(i)).is_some_and(|f| f.0 != i) {
                let before = self.before(i);
                let declared = is_name(before) && !matches!(before, "return" | "else" | "do" | "case" | "in");
                let in_list = before == "," && (self.around[i] == NONE || self.text(self.around[i]) != "(");
                if declared || in_list || self.changes(i) {
                    found.remove(self.text(i));
                }
            }
        }
        self.constants = found.into_iter().map(|(name, (_, v))| (name, v)).collect();
    }

    /// Whether the variable at `i` can have another value afterwards.
    fn changes(&self, i: usize) -> bool {
        let (before, after) = (self.before(i), self.text(i + 1));
        if matches!(before, "++" | "--") || matches!(after, "++" | "--") {
            return true;
        }
        if after.ends_with('=') && !matches!(after, "==" | "!=" | "<=" | ">=") {
            return true;
        }
        // Given to a function as it is, or in brackets of its own: `(i) = 0`.
        let given = matches!(before, "(" | ",") && matches!(after, ")" | ",") && self.text(self.around[i]) == "(";
        given && {
            let function = self.before(self.around[i]);
            !is_name(function) || self.changing.contains(function)
        }
    }

    /// Arrays, matrices and structures: a single `a = b` can do as much as thousands of additions.
    fn find_sizes(&mut self) -> Result<(), String> {
        let mut types: HashMap<&str, f64> = HashMap::new();
        let (mut sizes, mut arrays): (HashMap<&str, (f64, f64)>, _) = (HashMap::new(), HashMap::new());
        // Structures that are still open: name, end, and the numbers in them.
        let mut structures: Vec<(&str, usize, f64)> = vec![];
        for i in 0..self.words.len() {
            if structures.last().is_some_and(|s| s.1 == i) {
                let (name, _, size) = structures.pop().unwrap();
                types.insert(name, size.max(types.get(name).copied().unwrap_or(1.0)));
            }
            let t = self.text(i);
            if t == "struct" {
                let open = i + if self.text(i + 1) == "{" { 1 } else { 2 };
                if self.text(open) == "{" {
                    structures.push((self.text(open - 1), self.pair[open], 0.0));
                }
                continue;
            }
            // `struct S {...} name;` declares a variable as well.
            let t = if t == "}" { self.before(self.pair[i]) } else { t };
            let Some(one) = numbers(t).or(types.get(t).copied()) else { continue };
            let constant =
                self.before(i) == "const" || (matches!(self.before(i), "highp" | "mediump" | "lowp") && self.before(i - 1) == "const");
            let most = if constant { TABLE } else { NUMBERS };
            let (mut k, mut each) = (i + 1, one);
            let brackets = |k: &mut usize, each: &mut f64| -> Result<bool, String> {
                let mut any = false;
                while self.text(*k) == "[" {
                    *each *= self.length(*k)?;
                    (any, *k) = (true, self.pair[*k] + 1);
                }
                Ok(any)
            };
            let array = brackets(&mut k, &mut each)?;
            while is_name(self.text(k)) && self.text(k + 1) != "(" {
                let (name, name_at, mut all) = (self.text(k), k, each);
                k += 1;
                let array = brackets(&mut k, &mut all)? || array;
                if all > most {
                    return Err(self.odd(k - 1, &format!("{name} is too big, with {all} numbers")));
                }
                if let Some(s) = structures.last_mut() {
                    s.2 += all;
                } else if all > 16.0 {
                    arrays.insert(name_at, all * all / if constant { 600.0 } else { 60.0 });
                }
                if all > 4.0 {
                    let old = sizes.entry(name).or_default();
                    // One element of an array of plain numbers is little.
                    *old = (old.0.max(if array && one <= 4.0 { 0.0 } else { one }), old.1.max(all));
                }
                // Over its value to the next name of `float a[2], b;`. In the brackets of a function each has a type of its own.
                while !matches!(self.text(k), "," | ";" | ")" | "}" | "") {
                    k = self.after(k);
                }
                if self.text(k) == "," {
                    k += 1;
                    let next = self.text(k);
                    if numbers(next).is_some()
                        || types.contains_key(next)
                        || matches!(next, "in" | "out" | "inout" | "const" | "highp" | "mediump" | "lowp")
                    {
                        break;
                    }
                }
            }
        }
        (self.sizes, self.arrays) = (sizes, arrays);
        Ok(())
    }

    /// The number in the `[8]` that opens at `i`, or something not below it.
    fn length(&self, i: usize) -> Result<f64, String> {
        let inside = i + 1..self.pair[i];
        if inside.is_empty() {
            // As many as the values in the next round brackets.
            let open = (i..self.words.len()).find(|&k| matches!(self.text(k), "(" | ";")).filter(|&k| self.text(k) == "(");
            let open = open.ok_or_else(|| self.odd(i, "this array has no length"))?;
            return Ok((open..self.pair[open]).filter(|&k| self.text(k) == "," && self.around[k] == open).count() as f64 + 1.0);
        }
        let number = |k| value(self.text(k)).or_else(|| self.constants.get(self.text(k)).copied());
        if inside.len() == 1 {
            return number(i + 1).ok_or_else(|| self.odd(i, "the length of this array can't be read. Write a number"));
        }
        let mut most = 1.0;
        for k in inside {
            match number(k) {
                Some(n) => most *= n.abs() + 1.0,
                None if matches!(self.text(k), "+" | "-" | "*" | "/" | "(" | ")") => {}
                None => return Err(self.odd(i, "the length of this array can't be read. Write a number")),
            }
        }
        Ok(most)
    }

    /// The end of the statement that begins at `i`.
    fn end(&self, mut i: usize, deep: usize) -> Result<usize, String> {
        if deep > DEEP {
            return Err(self.odd(i, "too much inside each other"));
        }
        loop {
            match self.text(i) {
                "{" => return Ok(self.pair[i] + 1),
                "for" | "while" | "switch" => i = self.head(i)?.1 + 1,
                "if" => {
                    i = self.end(self.head(i)?.1 + 1, deep + 1)?;
                    if self.text(i) != "else" {
                        return Ok(i);
                    }
                    i += 1;
                }
                "do" => {
                    let end = self.end(i + 1, deep + 1)?;
                    return Ok(self.head(end)?.1 + 2);
                }
                _ => {
                    while !matches!(self.text(i), ";" | "}" | "") {
                        i = self.after(i);
                    }
                    return Ok((i + 1).min(self.words.len()));
                }
            }
        }
    }

    /// The brackets after the `for`, `while` or `if` at `i`.
    fn head(&self, i: usize) -> Result<(usize, usize), String> {
        if self.text(i + 1) == "(" { Ok((i + 1, self.pair[i + 1])) } else { Err(self.odd(i, "this loop has no condition in brackets")) }
    }

    /// How often `for (int i = 0; i < 64; i++)` turns at most, when its three parts are as plain as that and nothing else touches `i`.
    fn turns(&self, open: usize, a: usize, b: usize, close: usize, end: usize) -> Option<f64> {
        let number = |from: usize, to: usize| {
            let (minus, from) = if self.text(from) == "-" { (-1.0, from + 1) } else { (1.0, from) };
            let v = value(self.text(from)).or_else(|| self.constants.get(self.text(from)).copied());
            v.filter(|_| from + 1 == to).map(|v| v * minus)
        };
        let kind = open + if matches!(self.text(open + 1), "highp" | "mediump" | "lowp") { 2 } else { 1 };
        let name = self.text(kind + 1);
        // A `uint` never gets below 0.
        if !matches!(self.text(kind), "int" | "float") || self.text(kind + 2) != "=" || self.text(a + 1) != name {
            return None;
        }
        let (start, stop) = (number(kind + 3, a)?, number(a + 3, b)?);
        let by = match (self.text(b + 1), self.text(b + 2), close - b) {
            (n, "++", 3) | ("++", n, 3) if n == name => 1.0,
            (n, "--", 3) | ("--", n, 3) if n == name => -1.0,
            (n, "+=", _) if n == name => number(b + 3, close)?,
            (n, "-=", _) if n == name => -number(b + 3, close)?,
            _ => return None,
        };
        let forward = match self.text(a + 2) {
            "<" | "<=" => true,
            ">" | ">=" => false,
            _ => return None,
        };
        // So small a step that adding it changes nothing, or so big a number that it starts again from below.
        let far = start.abs().max(stop.abs());
        if by == 0.0 || forward != (by > 0.0) || far > 10_000.0 || by.abs() < far / 512.0 {
            return None;
        }
        let touched = (close + 1..end).any(|i| self.text(i) == name && self.changes(i));
        (!touched).then_some((((stop - start) / by).ceil() + 1.0).max(1.0))
    }

    /// Where the budget has to be asked, and what one pixel does besides.
    fn check(&self, trust: Trust) -> Result<(Vec<(usize, String)>, Work), String> {
        let mut c = Check { code: self, trust, done: vec![None; self.functions.len()], extra: vec![], deep: 0 };
        // What is outside of functions. The driver sees to it that nothing there calls one, and that constants are worked out before.
        let (mut all, mut i) = (Work::default(), 0);
        let none = Function { name: "", from: self.words.len(), end: 0 };
        for next in self.functions.iter().chain([&none]) {
            while i < next.from {
                let mut end = i;
                while end < next.from && self.text(end) != ";" {
                    end = self.after(end);
                }
                let work = c.work(i, end, NONE)?;
                let constant = (i..end).any(|k| self.text(k) == "const");
                all += if constant { Work { steps: 0.0, ..work } } else { work };
                i = end + 1;
            }
            i = next.end;
        }
        let mut most = Work::default();
        for f in 0..self.functions.len() {
            let w = c.function(f)?;
            if matches!(self.functions[f].name, "main" | "mainImage") {
                most = most.max(w);
            }
        }
        all += most;
        Ok((c.extra, all))
    }
}

struct Check<'c, 'w> {
    code: &'c Code<'w>,
    trust: Trust,
    /// For each function what it does, or that it is being looked at.
    done: Vec<Option<Option<Work>>>,
    extra: Vec<(usize, String)>,
    deep: usize,
}

impl Check<'_, '_> {
    fn function(&mut self, f: usize) -> Result<Work, String> {
        let Function { from, end, .. } = self.code.functions[f];
        match self.done[f] {
            Some(Some(w)) => return Ok(w),
            Some(None) => return Err(self.code.odd(from, "these functions seem to call each other in a circle")),
            None => self.done[f] = Some(None),
        }
        let w = self.work(from, end, f)?;
        self.done[f] = Some(Some(w));
        Ok(w)
    }

    /// The heaviest function that a call of `name` in function `by` can mean: without a promise only one that is written before.
    fn call(&mut self, name: &str, by: usize) -> Result<Work, String> {
        let mut most = Work::default();
        let Some(all) = self.code.named.get(name) else { return Ok(most) };
        for &f in all.iter().filter(|&&f| f < by || (f != by && self.code.promised.contains(name))) {
            let w = self.function(f)?;
            most = most.max(w);
        }
        Ok(most)
    }

    /// Everything from one word up to another, in function `by`.
    fn work(&mut self, from: usize, to: usize, by: usize) -> Result<Work, String> {
        self.deep += 1;
        if self.deep > DEEP {
            return Err(self.code.odd(from, "too much inside each other"));
        }
        let (code, mut all, mut i) = (self.code, Work::default(), from);
        while i < to {
            let mut turn = Work::default();
            match code.text(i) {
                "for" => {
                    let (open, close) = code.head(i)?;
                    let mut parts = (open + 1..close).filter(|&k| code.text(k) == ";" && code.around[k] == open);
                    let (Some(a), Some(b), None) = (parts.next(), parts.next(), parts.next()) else {
                        return Err(code.odd(i, "this loop doesn't have three parts"));
                    };
                    let end = code.end(close + 1, 0)?;
                    all += self.work(open + 1, a, by)?;
                    turn += self.work(a + 1, close, by)?;
                    turn += self.work(close + 1, end, by)?;
                    let turns = code.turns(open, a, b, close, end);
                    all.steps += match turns.map(|n| n * turn.steps.max(1.0)).filter(|n| self.trust.covers(*n)) {
                        Some(steps) => steps,
                        None => self.pay(a + 1, b, turn)?,
                    };
                    turn.size = written_out(turn, turns);
                    i = end;
                }
                "while" => {
                    let (open, close) = code.head(i)?;
                    let end = code.end(close + 1, 0)?;
                    turn += self.work(open + 1, end, by)?;
                    all.steps += self.pay(open + 1, close, turn)?;
                    turn.size = written_out(turn, None);
                    i = end;
                }
                "do" => {
                    let end = code.end(i + 1, 0)?;
                    let (open, close) = code.head(end)?;
                    if code.text(end) != "while" {
                        return Err(code.odd(i, "this “do” has no “while”"));
                    }
                    turn += self.work(i + 1, end, by)?;
                    turn += self.work(open + 1, close, by)?;
                    // The first turn comes before the question.
                    all.steps += turn.steps + self.pay(open + 1, close, turn)?;
                    turn.size = written_out(turn, None);
                    i = close + 1;
                }
                _ => {
                    all += self.word(i, by)?;
                    i += 1;
                }
            }
            all += Work { steps: 0.0, ..turn };
        }
        self.deep -= 1;
        Ok(all)
    }

    /// Puts the budget into a condition. Gives back what asking once more costs, when it is spent.
    fn pay(&mut self, from: usize, to: usize, turn: Work) -> Result<f64, String> {
        if from + 1 < to && is_name(self.code.text(from)) && is_name(self.code.text(from + 1)) {
            return Err(self.code.odd(from, "a loop can't declare a variable in its condition here"));
        }
        let ask = format!("_go({})", turn.steps.clamp(4.0, BUDGET as f64).ceil());
        if from == to {
            self.extra.push((from, ask));
        } else {
            self.extra.push((from, ask + "&&("));
            self.extra.push((to, ")".into()));
        }
        Ok(4.0)
    }

    fn word(&mut self, i: usize, by: usize) -> Result<Work, String> {
        let (text, next) = (self.code.text(i), self.code.text(i + 1));
        if matches!(text, "(" | ")" | "[" | "]" | "{" | "}" | "," | ";" | "." | ":") || self.code.words[i].is_directive() {
            return Ok(Work::default());
        }
        let mut w = Work { steps: 1.0, size: 1.0 + self.code.arrays.get(&i).unwrap_or(&0.0), index: next == "[" };
        // Whole matrices and arrays: each of their numbers is work, and one of a matrix is used several times in a product.
        let mut parts = |n: f64| {
            let n = if n > 16.0 { n } else { 4.0 * n };
            w += Work { steps: n, size: n, index: false };
        };
        if let Some((one, all)) = self.code.sizes.get(text) {
            parts(if next == "[" { one / 2.0 } else { all / 2.0 });
        }
        if is_name(text) && next == "(" && self.code.functions.get(by).is_none_or(|f| f.from != i) {
            match text {
                _ if text.starts_with("texture") || text.starts_with("texel") => (w.steps, w.size) = (25.0, 25.0),
                "inverse" | "determinant" | "outerProduct" | "transpose" | "matrixCompMult" => (w.steps, w.size) = (121.0, 401.0),
                _ if text.contains("pack") => (w.steps, w.size) = (61.0, 401.0),
                "fwidth" | "dFdx" | "dFdy" | "refract" => (w.steps, w.size) = (25.0, 161.0),
                // Drivers without an instruction for these work them out.
                "pow" => (w.steps, w.size) = (4.0, 60.0),
                "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "sinh" | "cosh" | "tanh" | "asinh" | "acosh" | "atanh" | "exp"
                | "exp2" | "log" | "log2" => (w.steps, w.size) = (4.0, 25.0),
                _ => match numbers(text).or(self.code.returned(text)) {
                    Some(n) => parts(n),
                    None => w.steps += 3.0,
                },
            }
            w += self.call(text, by)?;
        }
        Ok(w)
    }
}

/// The size of a loop. One whose turns aren't known here may still be short for a driver, which looks closer.
fn written_out(turn: Work, turns: Option<f64>) -> f64 {
    let turns = turns.unwrap_or(SHORT);
    let all = turns * turn.size;
    if turns <= SHORT && (turn.index || all <= WRITTEN_OUT) { all } else { turn.size }
}

/// How many numbers a type of GLSL has. None if it isn't one.
fn numbers(name: &str) -> Option<f64> {
    let digit = |i: usize| name.as_bytes().get(i).map(|c| c.wrapping_sub(b'0')).filter(|n| (2..=4).contains(n)).map(f64::from);
    match name {
        "float" | "int" | "uint" | "bool" => Some(1.0),
        "vec2" | "vec3" | "vec4" => digit(3),
        "ivec2" | "ivec3" | "ivec4" | "uvec2" | "uvec3" | "uvec4" | "bvec2" | "bvec3" | "bvec4" => digit(4),
        _ => {
            let size = name.strip_prefix("mat")?;
            match size.len() {
                1 => digit(3).map(|n| n * n),
                3 if &size[1..2] == "x" => Some(digit(3)? * digit(5)?),
                _ => None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// For what is known about loops with fixed bounds. It only decides how much the compiler would write out.
    const SMALL: Trust = Trust::Short(16384.0);

    fn guard(source: &str) -> Result<Guarded, String> {
        guard_with(source, SMALL)
    }

    /// How often the budget is asked, and the most steps besides it.
    fn asks(source: &str) -> Result<(usize, f64), String> {
        let g = guard(source)?;
        let asks = g.text.matches("_go(").count();
        Ok((asks, g.most - if asks > 0 { BUDGET as f64 } else { 0.0 }))
    }

    fn body(code: &str) -> String {
        format!("void mainImage(out vec4 c, in vec2 p) {{ {code} }}")
    }

    #[test]
    fn short_loops_stay_as_they_are() {
        for s in [
            "for (int i = 0; i < 64; i++) { a += b[i]; }",
            "const int STEPS = 90; for (int i = 0; i < STEPS; ++i) for (float j = 1.; j <= 2.5; j += .5) { x(float(j)); } for (highp int k = 5; k > -5; k -= 1);",
            "int format = 1; for (int i = 0; i < 9; i++) { a[i] = min(float(i), 1.); }",
        ] {
            assert_eq!(guard(&body(s)).unwrap().text, body(s));
        }
    }

    #[test]
    fn every_loop_asks() {
        for s in ["for (int i = 0; i < 9; i++) x();", "while (true) {}", "do x(); while (a);", "for (;;) for (int i = 0; i < 2; i++) {}"] {
            let g = guard_with(&body(s), Trust::NoLoop).unwrap();
            assert_eq!(g.text.matches("_go(").count(), s.matches("for").count() + s.matches("while").count(), "{s}");
            assert_eq!(verify(&(prelude() + &g.text)), Ok(()), "{s}");
            assert!(verify(&(prelude() + &body(s))).is_err(), "{s}");
        }
        let g = guard_with(&body("while (true) {}"), Trust::NoLoop).unwrap().text;
        assert!(verify(&(prelude() + &g + "void f() { _left = 9; }")).is_err());
        assert!(verify(&("#define X\n".to_string() + &prelude() + &g)).is_err());
        // A function that gives back a matrix counts like one.
        let steps = |s: &str| guard_with(s, Trust::NoLoop).unwrap().most;
        let twice = |t: &str| steps(&(format!("{t} f() {{ {t} a; return a; }}\n") + &body("f() * f();")));
        assert!(twice("mat4") > twice("float") + 100.0);
    }

    #[test]
    fn a_loop_without_a_known_end_asks_whatever_is_trusted() {
        let asks = |code: &str, trust| guard_with(&body(code), trust).unwrap().text.matches("_go(").count();
        for trust in [Trust::NoLoop, Trust::Short(1e9), Trust::Countable] {
            for s in [
                "while (true) {}", "do {} while (true);", "for (;;) {}", "for (int i = 0; i < n; i++) {}", "for (int i = 0; i < 9; i--) {}",
            ] {
                assert_eq!(asks(s, trust), 1, "{s} {trust:?}");
            }
        }
        // This one has a known end, after 10 turns.
        let known = "for (int i = 0; i < 9; i++) {}";
        let trusted = [Trust::Short(9.0), Trust::Short(1000.0), Trust::Countable];
        assert_eq!((asks(known, Trust::NoLoop), trusted.map(|t| asks(known, t))), (1, [1, 0, 0]));
    }

    #[test]
    fn everything_else_pays() {
        for (s, want) in [
            ("while (true) {}", "while ( _go(4)&&( true ) ) {}"),
            ("for (;;) {}", "for (; _go(4) ;) {}"),
            ("do { x++; } while (x < f(1, 2));", "do { x++; } while ( _go(10)&&( x < f(1, 2) ) );"),
            ("for (int i = 0; i < n; i++) x();", "for (int i = 0; _go(9)&&( i < n ) ; i++) x();"),
        ] {
            let words = |s: &str| s.split_whitespace().collect::<String>();
            assert_eq!(words(&guard(&body(s)).unwrap().text), words(&body(want)), "{s}");
        }
        for s in [
            "for (int i = 0; i < 9; i++) { i = 0; }",
            "for (int i = 0; i < 9; i++) i--;",
            "for (int i = 0; i < 9; i++) (i) = 0;",
            "for (int i = 0; i < 9; i++) i &= 1;",
            "for (int i = 0; i < 9; i++) i <<= 1;",
            "for (int i = 0; i < 9; i--) {}",
            "for (int i = 0; i < 9; i += 0) {}",
            "for (int i = 0; i < 99999; i++) {}",
            "for (int i = 2147483640; i <= 2147483647; i++) {}",
            "for (float f = 16777216.; f < 16777220.; f += .5) {}",
            "for (uint i = 3u; i >= 0u; i--) {}",
            "int i; for (i = 0; i < 9; i++) {}",
            "const int N = 4; { int N = 2000000000; for (int i = 0; i < N; i++) x++; }",
            "const int N = 4; { int a, N; for (int i = 0; i < N; i++) x++; }",
            "int nan = 2000000; for (int i = 0; i < nan; i++) x++;",
            "for (int i = 07777; i < 7777; i++) x++;",
            "for (int i = 0; i < 256; i++) for (int j = 0; j < 256; j++) x++;",
        ] {
            assert_eq!(asks(&body(s)).unwrap().0, 1, "{s}");
        }
        // Another function changes the counter.
        assert_eq!(asks(&("void z(inout int a) { a = 0; }".to_string() + &body("for (int i = 0; i < 9; i++) z(i);"))).unwrap().0, 1);
        assert_eq!(asks(&("void z(int a) { a = 0; }".to_string() + &body("for (int i = 0; i < 9; i++) z(i);"))).unwrap().0, 0);
        // The loop comes from a macro, whole or in parts, or its word is cut in two.
        for s in [
            "#define W while\nX W(true) {}", "#define LOOP(n) for (int i = 0; i < n; i++)\nX LOOP(k) {}", "#define L while(\nX L true) {}",
            "X whi\\\nle(true) {}",
        ] {
            let (lines, code) = s.split_once('X').unwrap();
            assert_eq!(asks(&(lines.to_string() + &body(code))).unwrap().0, 1, "{s}");
        }
    }

    #[test]
    fn adds_up_what_functions_do() {
        let add = |s: &str| asks(s).unwrap();
        let nest = "for (int i = 0; i < 40; i++) for (int j = 0; j < 40; j++)";
        // 1,600 turns alone are little, 1,600 times 1,600 are not: the inner one of the loops around the call pays.
        let a = format!("float a(float x) {{ {nest} x += 1.; return x; }}\n");
        let (asks_a, steps) = add(&(a.clone() + &body("c.x = a(p.x);")));
        assert!(asks_a == 0 && (6400.0..16384.0).contains(&steps), "{steps}");
        assert_eq!(add(&(a.clone() + &body(&format!("{nest} c.x = a(p.x);")))).0, 1);
        // Many calls one after the other: with every loop paying they fit again.
        assert!(add(&(a.clone() + &body(&"c.x += a(p.x);".repeat(60)))).0 > 0);
        // The same functions, the other one written later: only a promise makes it possible to call it.
        let promise = "float a(float x);\n".to_string() + &body("for (int i = 0; i < 9; i++) c.x = a(p.x);") + &a;
        assert_eq!(add(&promise).0, 1);
        // An overload that calls another one.
        assert!(
            add(&("float h(float x) { return x; } float h(vec2 x) { return h(x.x); } float h(vec3 x) { return h(x.xy); }".to_string()
                + &body("c.x = h(p);")))
            .0 == 0
        );
        // Heavy turns cost more.
        let cost = |s: &str| guard(&body(s)).unwrap().text.split_once("_go(").unwrap().1.split_once(')').unwrap().0.parse::<f64>().unwrap();
        assert!(cost("while (true) { c += textureLod(photo, p, 0.); }") > 25.0);
        assert!(cost("mat4 m; while (true) m = m * m;") > 20.0);
        assert!(cost("float a[400], b[400]; while (true) a = b;") > 300.0);
        assert!(cost("struct S { float a[100]; }; S s, t[3]; while (true) s = t[1];") > 90.0);
        assert!(cost("struct { float a[100]; } s, t; while (true) s.a = t.a;") > 90.0);
    }

    #[test]
    fn what_is_too_much_or_cannot_be_read_is_refused() {
        let refused = |s: &str, why: &str| {
            let e = guard(s).err().unwrap_or_else(|| panic!("{s:.80}"));
            assert!(e.contains(why), "{s:.80}: {e}");
        };
        let mut tree = String::from("float f0(float x) { return fract(x); }\n");
        (1..=30).for_each(|i| tree += &format!("float f{i}(float x) {{ return f{0}(x) + f{0}(x + 1.); }}\n", i - 1));
        refused(&(tree.clone() + &body("c.x = f30(p.x);")), "too large: over a billion words");
        // The loops pay for the steps, but the compiler would still write them all out.
        refused(&(tree.replace("return fract(x)", "while (x > 1.) x = fract(x); return x") + &body("c.x = f16(p.x);")), "too large");
        assert!(guard(&(tree + &body("c.x = f9(p.x);"))).is_ok());
        refused("void a(); void b() { a(); } void a() { b(); }", "circle");
        refused("float a[5000];", "too big");
        refused("const float a[9000];", "too big");
        refused("const float a[7000]; const float b[7000];", "too large");
        refused("struct S { vec4 a[100]; }; S s[100];", "too big");
        refused("float a[1 << 20];", "length");
        refused("const int nan = 9999; float a[nan];", "too big");
        assert!(guard("const float a[5000];").is_ok());
        assert!(guard(&body("float a[1000]; a[int(p.x)] = 1.; c.x = a[int(p.y)];")).is_ok());
        refused(&body("float a[1400], b[1400], c[1400], d[1400]; d = c = b = a;"), "too large");
        // Short loops with an array inside each other, which a driver writes out.
        let nest = |n: usize| "for (int i = 0; i < 32; i++) ".repeat(n);
        refused(&body(&format!("float a[32]; {} a[i] += a[i] * p.x;", nest(4))), "too large");
        assert!(guard(&body(&format!("float a[32]; {} a[i] += a[i] * p.x;", nest(2)))).is_ok());
        assert!(guard(&body(&format!("float a; {} a += a * p.x;", nest(4)))).is_ok());
        refused(&body(&format!("mat4 m; {}", "m = m * m;".repeat(2000))), "too large");
        for s in ["for (int i = 0)", "while true {}", "for (int i = 0; bool b = true;) {}", "do {} if (true);", "for (int i = 0; i < 9) {}"]
        {
            assert!(guard(&body(s)).is_err(), "{s}");
        }
        for s in ["}", "(", "( ]", "void mainImage() { _left = 9; }", "#define A _go\nA"] {
            assert!(guard(s).is_err(), "{s}");
        }
        assert!(guard("x;\ny;\n)").err().unwrap().starts_with("line 3:"));
        refused(&body(&"for(;;)".repeat(100_000)), "inside each other");
        refused(&body(&"if(a)".repeat(100_000)), "");
    }
}
