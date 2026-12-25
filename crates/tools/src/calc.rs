//! The calculator.
use crate::number::Number;
use std::f64::consts;

/// Longer lines and deeper brackets are not something a person typed.
const LONGEST: usize = 1_000;
const DEEPEST: usize = 60;

#[derive(Debug, PartialEq)]
pub struct Sum {
    pub value: Number,
    /// 16, 8 or 2: "255 in hex".
    pub base: u32,
}

/// What a line that is a sum comes to. None when it isn't one; an error when it is one without an answer, such as 1 / 0.
/// `typing` also takes a sum that isn't finished: "12 * 7 +".
pub fn sum(line: &str, typing: bool) -> Option<Result<Sum, String>> {
    let line = line.trim();
    if line.is_empty() || line.len() > LONGEST || is_date(line) {
        return None;
    }
    let line = line.strip_prefix('=').unwrap_or(line);
    let line = line.strip_suffix('=').unwrap_or(line).to_lowercase();
    let (line, base) = match line.rsplit_once([' ', ')']).map(|(_, word)| word) {
        Some(word @ ("hex" | "hexadecimal")) => (without_target(&line, word)?, 16),
        Some(word @ ("octal" | "oct")) => (without_target(&line, word)?, 8),
        Some(word @ ("binary" | "bin")) => (without_target(&line, word)?, 2),
        Some(word @ ("decimal" | "dec")) => (without_target(&line, word)?, 10),
        _ => (line.as_str(), 0),
    };
    let mut tokens = tokens(line)?;
    let mut result = Parser::run(&tokens, base != 0);
    while typing && matches!(result, Err(Trouble::NotASum)) && matches!(tokens.last(), Some(Token::Op(_) | Token::Open)) {
        tokens.pop();
        result = Parser::run(&tokens, base != 0);
    }
    match result {
        Ok(value) if matches!(base, 2 | 8 | 16) && value.integer().is_none() => {
            Some(Err("Only whole numbers can be written that way".into()))
        }
        Ok(value) => Some(Ok(Sum { value, base: if base == 0 { 10 } else { base } })),
        Err(Trouble::NoAnswer(why)) => Some(Err(why.into())),
        Err(Trouble::NotASum) => None,
    }
}

/// What a number or a sum comes to, for other tools.
pub fn value(text: &str) -> Option<Number> {
    if text.len() > LONGEST {
        return None;
    }
    Parser::run(&tokens(&text.trim().to_lowercase())?, true).ok()
}

/// Without " in hex".
fn without_target<'a>(line: &'a str, word: &str) -> Option<&'a str> {
    let line = line.strip_suffix(word)?.trim_end();
    ["to", "in", "as"].iter().find_map(|w| line.strip_suffix(w)).filter(|l| l.ends_with([' ', ')'])).map(str::trim_end)
}

/// 2026-12-24 is a day, not 1990. The same for 24/12/2026.
fn is_date(line: &str) -> bool {
    let parts: Vec<&str> = line.split(['-', '/']).collect();
    let lengths: Vec<usize> = parts.iter().map(|p| p.len()).collect();
    let digits = parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit()));
    digits && if line.contains('-') { matches!(lengths[..], [4, 1..=2, 1..=2]) } else { matches!(lengths[..], [1..=2, 1..=2, 4]) }
}

impl Sum {
    /// As shown, and as copied.
    pub fn text(&self) -> (String, String) {
        let whole = |digits: String, prefix: &str, n: i128| format!("{}{prefix}{digits}", if n < 0 { "-" } else { "" });
        let text = match (self.base, self.value.integer()) {
            (16, Some(n)) => whole(format!("{:x}", n.unsigned_abs()), "0x", n),
            (8, Some(n)) => whole(format!("{:o}", n.unsigned_abs()), "0o", n),
            (2, Some(n)) => whole(format!("{:b}", n.unsigned_abs()), "0b", n),
            _ => {
                let digits = self.value.text().0;
                return (crate::number::grouped(&digits), digits);
            }
        };
        (text.clone(), text)
    }
    pub fn rounded(&self) -> bool {
        self.value.text().1
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(Number),
    /// Written as 0xff: alone it is already a question.
    Based(Number),
    Word(String),
    /// + - * / ^ m (modulo by name)
    Op(char),
    Percent,
    Of,
    Off,
    Factorial,
    Degrees,
    Open,
    Close,
    Comma,
}

fn tokens(line: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = line.chars().collect();
    let mut out: Vec<Token> = vec![];
    // Inside a function's brackets a comma separates its values. Elsewhere it belongs to a number.
    let mut brackets: Vec<bool> = vec![];
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        let value_before = matches!(
            out.last(),
            Some(Token::Number(_) | Token::Based(_) | Token::Close | Token::Percent | Token::Factorial | Token::Degrees)
        );
        i += 1;
        let token = match c {
            _ if c.is_whitespace() => continue,
            '0'..='9' | '.' => {
                let (token, end) = number(&chars, i - 1, brackets.contains(&true))?;
                i = end;
                token
            }
            // "3 x 4" and "1920x1080".
            'x' if value_before && !chars.get(i).is_some_and(|c| c.is_alphabetic()) => Token::Op('*'),
            'a'..='z' | 'π' | 'τ' | '√' => {
                let mut word = String::from(c);
                while c.is_ascii() && chars.get(i).is_some_and(|c| c.is_ascii_lowercase()) {
                    word.push(chars[i]);
                    i += 1;
                }
                // log2, log10 and atan2, but not 2pi2.
                while matches!(word.as_str(), "log" | "log1" | "atan") && chars.get(i).is_some_and(|c| matches!(c, '0' | '1' | '2')) {
                    word.push(chars[i]);
                    i += 1;
                }
                match word.as_str() {
                    "of" => Token::Of,
                    "off" => Token::Off,
                    "mod" => Token::Op('m'),
                    "deg" | "degrees" => Token::Degrees,
                    "times" => Token::Op('*'),
                    "plus" => Token::Op('+'),
                    "minus" => Token::Op('-'),
                    _ => Token::Word(word),
                }
            }
            '*' if chars.get(i) == Some(&'*') => {
                i += 1;
                Token::Op('^')
            }
            '+' | '/' | '^' | '*' | '-' => Token::Op(c),
            '−' | '–' => Token::Op('-'),
            '×' | '·' => Token::Op('*'),
            '÷' => Token::Op('/'),
            '²' | '³' => {
                out.push(Token::Op('^'));
                Token::Number(Number::whole(if c == '²' { 2 } else { 3 }))
            }
            '%' => Token::Percent,
            '!' => Token::Factorial,
            '°' => Token::Degrees,
            '(' | '[' => {
                brackets.push(matches!(out.last(), Some(Token::Word(w)) if !constant(w).is_some()));
                Token::Open
            }
            ')' | ']' => {
                brackets.pop();
                Token::Close
            }
            ',' | ';' => Token::Comma,
            _ => return None,
        };
        out.push(token);
    }
    Some(out)
}

/// A number that starts at `start`, and where it ends.
fn number(chars: &[char], start: usize, in_function: bool) -> Option<(Token, usize)> {
    let digits_from = |from: usize, base: u32| chars[from..].iter().take_while(|c| c.is_digit(base) || **c == '_').count();
    if chars[start] == '0'
        && let Some(base) = chars.get(start + 1).and_then(|c| match c {
            'x' => Some(16),
            'b' => Some(2),
            'o' => Some(8),
            _ => None,
        })
        && digits_from(start + 2, base) > 0
    {
        let end = start + 2 + digits_from(start + 2, base);
        let digits: String = chars[start + 2..end].iter().filter(|c| **c != '_').collect();
        let whole = !chars.get(end).is_some_and(|c| c.is_alphanumeric());
        return Some((Token::Based(Number::whole(i128::from_str_radix(&digits, base).ok().filter(|_| whole)?)), end));
    }
    // Digits, with a comma, a point, a space or another separator between groups.
    let mut groups = vec![String::new()];
    let mut marks = vec![];
    let mut i = start;
    while let Some(&c) = chars.get(i) {
        let digit_next = chars.get(i + 1).is_some_and(char::is_ascii_digit);
        match c {
            '0'..='9' => groups.last_mut()?.push(c),
            '.' => {
                marks.push('.');
                groups.push(String::new());
            }
            '_' | '\'' if digit_next => {}
            ',' if digit_next && !in_function => {
                marks.push(',');
                groups.push(String::new());
            }
            // "1 000 000": exactly three digits must follow.
            ' ' | '\u{a0}' | '\u{202f}' | '\u{2009}' if digit_next && marks.is_empty() => {
                if digits_from(i + 1, 10) != 3 {
                    return None;
                }
            }
            _ => break,
        }
        i += 1;
    }
    let points = marks.iter().filter(|m| **m == '.').count();
    let commas = marks.len() - points;
    let thousands = |groups: &[String]| {
        let (first, rest) = groups.split_first().unwrap();
        let (last, middle) = rest.split_last().unwrap();
        // Two digits in the middle: 1,00,000 in India.
        (1..=3).contains(&first.len()) && first != "0" && last.len() == 3 && middle.iter().all(|g| matches!(g.len(), 2 | 3))
    };
    let text = match (commas, points) {
        (0, 0) => groups.concat(),
        (0, 1) => groups.join("."),
        (_, 0) if thousands(&groups) => groups.concat(),
        (1, 0) => groups.join("."), // 1,5 as many countries write it.
        (_, 1) if marks.last() == Some(&'.') && thousands(&groups[..groups.len() - 1]) => {
            let (part, whole) = groups.split_last()?;
            format!("{}.{part}", whole.concat())
        }
        _ => return None,
    };
    if text == "." {
        return None;
    }
    let mut value = Number::parse(&text)?;
    // 1.5e3
    if chars.get(i) == Some(&'e') {
        let sign = matches!(chars.get(i + 1), Some('+' | '-')) as usize;
        let count = digits_from(i + 1 + sign, 10);
        if count > 0 {
            let exponent: i128 = chars[i + 1 + sign..i + 1 + sign + count].iter().collect::<String>().parse().ok()?;
            let exponent = if chars[i + 1] == '-' { -exponent } else { exponent };
            value = value.mul(Number::whole(10).pow(Number::whole(exponent))?)?;
            i += 1 + sign + count;
        }
    }
    Some((Token::Number(value), i))
}

fn constant(word: &str) -> Option<f64> {
    Some(match word {
        "pi" | "π" => consts::PI,
        "tau" | "τ" => consts::TAU,
        "e" => consts::E,
        "phi" => consts::GOLDEN_RATIO,
        _ => return None,
    })
}

enum Trouble {
    NotASum,
    NoAnswer(&'static str),
}
use Trouble::*;
type Result2<T> = Result<T, Trouble>;

const TOO_LARGE: Trouble = NoAnswer("The answer is too large");
const NOT_REAL: Trouble = NoAnswer("There is no real number for that");

struct Parser<'a> {
    tokens: &'a [Token],
    depth: usize,
    /// Something was calculated. A number or a word alone is not a sum.
    worked: bool,
}

impl Parser<'_> {
    fn run(tokens: &[Token], worked: bool) -> Result2<Number> {
        let mut p = Parser { tokens, depth: 0, worked };
        let value = p.sum()?;
        if p.tokens.is_empty() && p.worked { Ok(value) } else { Err(NotASum) }
    }

    fn take(&mut self, token: &Token) -> bool {
        let found = self.tokens.first() == Some(token);
        self.tokens = &self.tokens[found as usize..];
        found
    }

    fn deeper<T>(&mut self, inner: impl FnOnce(&mut Self) -> Result2<T>) -> Result2<T> {
        if self.depth == DEEPEST {
            return Err(NotASum);
        }
        self.depth += 1;
        let result = inner(self);
        self.depth -= 1;
        result
    }

    fn sum(&mut self) -> Result2<Number> {
        let (mut value, _) = self.product()?;
        loop {
            let minus = match self.tokens.first() {
                Some(Token::Op('+')) => false,
                Some(Token::Op('-')) => true,
                _ => return Ok(value),
            };
            self.tokens = &self.tokens[1..];
            self.worked = true;
            let (mut right, percent) = self.product()?;
            if percent {
                // 50 + 10% adds a tenth of the 50.
                right = value.mul(right).ok_or(TOO_LARGE)?;
            }
            value = value.add(if minus { right.neg() } else { right }).ok_or(TOO_LARGE)?;
        }
    }

    /// Also tells if it is just a percentage.
    fn product(&mut self) -> Result2<(Number, bool)> {
        let (mut value, mut percent) = self.signed()?;
        loop {
            let op = match self.tokens.first() {
                Some(Token::Op(c @ ('*' | '/' | 'm'))) => *c,
                Some(Token::Of) => '*',
                Some(Token::Off) => 'o',
                // "10 % 3" is what is left of a division: something to divide by follows.
                Some(Token::Number(_) | Token::Based(_) | Token::Word(_) | Token::Open) if percent => {
                    value = value.mul(Number::whole(100)).ok_or(TOO_LARGE)?;
                    let (right, _) = self.power()?;
                    value = modulo(value, right)?;
                    (self.worked, percent) = (true, false);
                    continue;
                }
                // 2(3 + 4), 2 pi: but "2 3" is nothing, and "7e" is a word.
                Some(Token::Open | Token::Word(_)) => {
                    let letter = self.tokens.first() == Some(&Token::Word("e".into()));
                    let (right, _) = self.power()?;
                    self.worked |= !letter;
                    value = value.mul(right).ok_or(TOO_LARGE)?;
                    percent = false;
                    continue;
                }
                _ => return Ok((value, percent)),
            };
            self.tokens = &self.tokens[1..];
            let was = std::mem::take(&mut percent);
            self.worked = true;
            let (right, _) = self.signed()?;
            value = match op {
                '*' => value.mul(right).ok_or(TOO_LARGE)?,
                '/' if right.is_zero() => return Err(NoAnswer("Nothing can be divided by 0")),
                '/' => value.div(right).ok_or(TOO_LARGE)?,
                // 20% off 50
                'o' if was => value.neg().add(Number::whole(1)).and_then(|v| v.mul(right)).ok_or(TOO_LARGE)?,
                'o' => return Err(NotASum),
                _ => modulo(value, right)?,
            };
        }
    }

    fn signed(&mut self) -> Result2<(Number, bool)> {
        if self.take(&Token::Op('-')) {
            return self.deeper(|p| p.signed()).map(|(v, percent)| (v.neg(), percent));
        }
        if self.take(&Token::Op('+')) {
            return self.deeper(|p| p.signed());
        }
        self.power()
    }

    fn power(&mut self) -> Result2<(Number, bool)> {
        let (base, percent) = self.postfix()?;
        if !self.take(&Token::Op('^')) {
            return Ok((base, percent));
        }
        self.worked = true;
        let (exponent, _) = self.deeper(|p| p.signed())?;
        if base.is_zero() && exponent.to_f64() < 0.0 {
            return Err(NoAnswer("Nothing can be divided by 0"));
        }
        let real = base.to_f64() >= 0.0 || exponent.integer().is_some();
        Ok((base.pow(exponent).ok_or(if real { TOO_LARGE } else { NOT_REAL })?, false))
    }

    fn postfix(&mut self) -> Result2<(Number, bool)> {
        let mut value = self.value()?;
        loop {
            if self.take(&Token::Percent) {
                return Ok((value.div(Number::whole(100)).ok_or(TOO_LARGE)?, true));
            } else if self.take(&Token::Factorial) {
                self.worked = true;
                value = factorial(value)?;
            } else if self.take(&Token::Degrees) {
                value = Number::float(value.to_f64().to_radians()).ok_or(TOO_LARGE)?;
            } else {
                return Ok((value, false));
            }
        }
    }

    fn value(&mut self) -> Result2<Number> {
        let Some((first, rest)) = self.tokens.split_first() else { return Err(NotASum) };
        self.tokens = rest;
        match first {
            Token::Number(n) => Ok(*n),
            Token::Based(n) => {
                self.worked = true;
                Ok(*n)
            }
            Token::Open => {
                let value = self.deeper(|p| p.sum())?;
                self.close()?;
                Ok(value)
            }
            Token::Word(word) => {
                if let Some(value) = constant(word) {
                    return Ok(Number::Float(value));
                }
                let mut values = vec![];
                if self.take(&Token::Open) {
                    if self.take(&Token::Close) {
                        return Err(NotASum);
                    }
                    loop {
                        values.push(self.deeper(|p| p.sum())?);
                        if !self.take(&Token::Comma) {
                            break;
                        }
                    }
                    self.close()?;
                } else {
                    // "sqrt 16"
                    values.push(self.deeper(|p| p.postfix())?.0);
                }
                self.worked = true;
                function(word, &values)
            }
            _ => Err(NotASum),
        }
    }

    /// Brackets left open at the end are fine.
    fn close(&mut self) -> Result2<()> {
        if self.take(&Token::Close) || self.tokens.is_empty() { Ok(()) } else { Err(NotASum) }
    }
}

fn modulo(a: Number, b: Number) -> Result2<Number> {
    let times = a.div(b).ok_or(NoAnswer("Nothing can be divided by 0"))?.floor();
    b.mul(times).and_then(|n| a.add(n.neg())).ok_or(TOO_LARGE)
}

fn factorial(n: Number) -> Result2<Number> {
    let n = n.integer().filter(|n| *n >= 0).ok_or(NoAnswer("Factorials need a whole number from 0"))?;
    if n > 170 {
        return Err(TOO_LARGE);
    }
    (2..=n).try_fold(Number::whole(1), |all, n| all.mul(Number::whole(n))).ok_or(TOO_LARGE)
}

fn function(name: &str, values: &[Number]) -> Result2<Number> {
    let largest = |a: Number, b: Number| if b.to_f64() > a.to_f64() { b } else { a };
    let total = || values.iter().try_fold(Number::whole(0), |all, n| all.add(*n)).ok_or(TOO_LARGE);
    let whole = |n: Number| n.integer().ok_or(NoAnswer("That needs whole numbers"));
    match name {
        "max" => return Ok(values.iter().copied().reduce(largest).unwrap()),
        "min" => return Ok(values.iter().map(|n| n.neg()).reduce(largest).unwrap().neg()),
        "sum" => return total(),
        "avg" | "average" | "mean" => return total()?.div(Number::whole(values.len() as i128)).ok_or(TOO_LARGE),
        _ => {}
    }
    let f = |f: f64| {
        // sin(pi) is 0 and not 0.00000000000000012.
        Number::float(if f.abs() < 1e-15 { 0.0 } else { f }).ok_or(if f.is_nan() { NOT_REAL } else { TOO_LARGE })
    };
    let half = Number::Exact(1, 2);
    match *values {
        [n] => {
            let x = n.to_f64();
            match name {
                "sqrt" | "√" => f(x.sqrt()),
                "cbrt" => f(x.cbrt()),
                "abs" => Ok(if x < 0.0 { n.neg() } else { n }),
                "floor" => Ok(n.floor()),
                "ceil" => Ok(n.neg().floor().neg()),
                "trunc" | "int" => Ok(if x < 0.0 { n.neg().floor().neg() } else { n.floor() }),
                "round" => round(n, half),
                "ln" | "log" | "lg" | "log2" | "log10" if x <= 0.0 => Err(NoAnswer("Logarithms need a number above 0")),
                "ln" => f(x.ln()),
                "log" | "lg" | "log10" => f(x.log10()),
                "log2" => f(x.log2()),
                "exp" => f(x.exp()),
                "sin" => f(x.sin()),
                "cos" => f(x.cos()),
                "tan" if x.cos().abs() < 1e-15 => Err(NoAnswer("The tangent has no value there")),
                "tan" => f(x.tan()),
                "asin" | "arcsin" => f(x.asin()),
                "acos" | "arccos" => f(x.acos()),
                "atan" | "arctan" => f(x.atan()),
                "sinh" => f(x.sinh()),
                "cosh" => f(x.cosh()),
                "tanh" => f(x.tanh()),
                _ => Err(NotASum),
            }
        }
        [a, b] => match name {
            "round" => {
                let places = Number::whole(10).pow(Number::whole(whole(b)?.clamp(-30, 30))).ok_or(TOO_LARGE)?;
                round(a.mul(places).ok_or(TOO_LARGE)?, half)?.div(places).ok_or(TOO_LARGE)
            }
            "pow" => a.pow(b).ok_or(TOO_LARGE),
            "mod" => modulo(a, b),
            "log" => f(a.to_f64().ln() / b.to_f64().ln()),
            "atan2" => f(a.to_f64().atan2(b.to_f64())),
            "hypot" => f(a.to_f64().hypot(b.to_f64())),
            "gcd" | "lcm" => {
                let (a, b) = (whole(a)?, whole(b)?);
                let (mut x, mut y) = (a.unsigned_abs(), b.unsigned_abs());
                while y != 0 {
                    (x, y) = (y, x % y);
                }
                let gcd = i128::try_from(x).map_err(|_| TOO_LARGE)?;
                match (name, gcd) {
                    ("gcd", _) | (_, 0) => Ok(Number::whole(gcd)),
                    _ => Number::whole((a / gcd).saturating_abs()).mul(Number::whole(b.saturating_abs())).ok_or(TOO_LARGE),
                }
            }
            _ => Err(NotASum),
        },
        _ => Err(NotASum),
    }
}

/// Halves away from 0.
fn round(n: Number, half: Number) -> Result2<Number> {
    let negative = n.to_f64() < 0.0;
    let up = if negative { n.neg() } else { n }.add(half).ok_or(TOO_LARGE)?.floor();
    Ok(if negative { up.neg() } else { up })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(line: &str) -> String {
        match sum(line, false) {
            None => "-".into(),
            Some(Ok(sum)) => sum.text().0,
            Some(Err(e)) => e,
        }
    }

    #[test]
    #[rustfmt::skip]
    fn sums() {
        for (line, want) in [
            ("18 * 1.21", "21.78"), ("0.1 + 0.2", "0.3"), ("1.1*1.1", "1.21"), ("19.99 * 3", "59.97"), ("100/3", "33.3333333333"), ("1/3*3", "1"),
            ("2 + 3 * 4", "14"), ("(2 + 3) * 4", "20"), ("10 - 2 - 3", "5"), ("2^3^2", "512"), ("-2^2", "-4"), ("2^-1", "0.5"), ("2**10", "1,024"),
            ("2--3", "5"), ("2*-3", "-6"), ("-(2+3)", "-5"), ("12÷4×3−1", "8"), ("3 x 4", "12"), ("1920x1080", "2,073,600"), ("3x(2+1)", "9"),
            ("20% of 50", "10"), ("50 + 10%", "55"), ("50 - 10%", "45"), ("50 * 10%", "5"), ("100 + 10% + 10%", "121"), ("20% off 50", "40"),
            ("10 % 3", "1"), ("10 % (2+1)", "1"), ("-7 mod 3", "2"), ("50% - 3", "-2.5"), ("5.5 mod 2", "1.5"), ("200 / 50%", "400"),
            ("5!", "120"), ("3!!", "720"), ("25!", "15,511,210,043,330,985,984,000,000"), ("2^100", "1,267,650,600,228,229,401,496,703,205,376"),
            ("sqrt(16)", "4"), ("sqrt 16 + 1", "5"), ("√16", "4"), ("sqrt(2)^2", "2"), ("5² + 1", "26"), ("cbrt(27)", "3"), ("log(1000)", "3"),
            ("log2(8)", "3"), ("log10(100)", "2"), ("ln(e)", "1"), ("sin(pi)", "0"), ("sin(30°)", "0.5"), ("cos(60 deg)", "0.5"), ("2pi", "6.2831853072"),
            ("max(1,2,3)", "3"), ("min(1, 1000)", "1"), ("avg(1,2)", "1.5"), ("round(2.567, 2)", "2.57"), ("round(-2.5)", "-3"), ("floor(-1.5)", "-2"),
            ("ceil(1.2)", "2"), ("abs(-3)", "3"), ("gcd(12, 18)", "6"), ("lcm(4,6)", "12"), ("max(2, max(1 000, 3)) + 1,000", "2,000"),
            ("0xff", "255"), ("0xff + 0b11", "258"), ("0o17", "15"), ("255 in hex", "0xff"), ("(1+9) to binary", "0b1010"), ("0xff in decimal", "255"),
            ("8 as octal", "0o10"), ("-255 in hex", "-0xff"),
            ("1,234,567.5 + 1", "1,234,568.5"), ("1,000 * 2", "2,000"), ("1,00,000 + 1", "100,001"), ("1,5 * 2", "3"), ("0,125 * 8", "1"),
            ("1 000 000 + 1", "1,000,001"), ("1_000 + 1", "1,001"), ("1.5e3 + 1", "1,501"), ("1e-3 * 1", "0.001"), ("2 * e", "5.4365636569"),
            ("1+1=", "2"), ("=1+1", "2"), ("(1+2", "3"), ("((1+2)*3", "9"), ("[1+2]*2", "6"), ("2(3+4)", "14"), ("(1+1)(2+2)", "8"), (".5 + .5", "1"),
            ("5. + 1", "6"), ("1/7", "0.1428571429"), ("1/1024", "0.0009765625"), ("0.0000001 * 0.0000001", "0.00000000000001"),
            ("10000000000000/3", "3,333,333,333,333.33"), ("99999999999.99 + 0.01", "100,000,000,000"), ("1e30 * 1.5", "1,500,000,000,000,000,000,000,000,000,000"),
            ("2^200", "1.6069380443e60"), ("1/3e20", "3.3333333333e-21"), ("5 plus 3 times 2", "11"), ("0^0", "1"), ("(-1)^99999999999", "-1"),
        ] {
            assert_eq!(answer(line), want, "{line}");
        }
    }

    #[test]
    fn sums_without_an_answer() {
        for (line, part) in [
            ("1/0", "divided by 0"),
            ("5 % 0", "divided by 0"),
            ("0^-1", "divided by 0"),
            ("sqrt(-1)", "real number"),
            ("(-8)^0.5", "real number"),
            ("9^9^9^9", "too large"),
            ("200!", "too large"),
            ("2.5!", "whole number"),
            ("ln(0)", "above 0"),
            ("tan(90°)", "tangent"),
            ("1.5+1 in hex", "whole numbers"),
            ("1e999999999999 * 2", "-"),
            ("gcd(1.5, 2)", "whole numbers"),
        ] {
            assert!(answer(line).contains(part), "{line}: {}", answer(line));
        }
    }

    #[test]
    fn other_lines_are_no_sums() {
        for line in [
            "", " ", "7zip", "e", "x", "pi", "42", "-5", "1,234", "50%", "firefox", "0ad", "2048", "1password", "4k video", "7-zip", "c++",
            "g++", "x-plane", "e-mail", "max", "sin", "sqrt()", "3.5.1", "10.0.0.1", "10.0.0.1 + 1", "2 3", "1 23 + 1", "2026-12-24",
            "24/12/2026", "hello + 1", "()", "(", ")", "+", "1 +", "1 + ) 2", "2e", "3d", "max(1,)", "off", "of", "20 off 50", "in hex",
            "a in hex", "hex", "$ 1+1", "1 = 1", "0x", "0xfg", "12:30", "5 km", "é", "1..2 + 3", "%", "!", "5 % ",
        ] {
            assert_eq!(answer(line), "-", "{line}");
        }
        // While typing, the last sign doesn't count yet.
        for (line, want) in [("12*7+", Some("84")), ("12*7+(", Some("84")), ("12 +", None), ("(", None), ("7-", None)] {
            assert_eq!(sum(line, true).map(|s| s.unwrap().text().0), want.map(String::from), "{line}");
        }
    }

    #[test]
    fn nothing_hangs_or_crashes() {
        let start = std::time::Instant::now();
        for line in [
            "(".repeat(100_000),
            "(".repeat(900),
            "-".repeat(900) + "1",
            "2^".repeat(400) + "2",
            "9!".to_string() + &"!".repeat(900),
            "sqrt ".repeat(190) + "2",
        ] {
            let _ = sum(&line, true);
        }
        const PIECES: &[&str] = &[
            "1", "2", "9", "0", ".", ",", " ", "+", "-", "*", "/", "^", "%", "!", "(", ")", "e", "pi", "x", "0x", "f", "of", "off", "mod",
            "sqrt", "max(", "round(", "°", "²", "170", "1e300", "99999999999999999999999999999999999999", "0.00000000000000000001", "log",
            "in hex", "=", "é", "gcd(", "lcm(", "170141183460469231731687303715884105727",
        ];
        let mut seed = 7u64;
        let mut answers = 0;
        for _ in 0..200_000 {
            let mut next = |n: usize| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (seed >> 33) as usize % n
            };
            let line: String = (0..1 + next(9)).map(|_| PIECES[next(PIECES.len())]).collect();
            if let Some(Ok(s)) = sum(&line, true) {
                answers += 1;
                let (shown, copied) = s.text();
                assert!(!shown.is_empty() && !copied.contains("inf") && !copied.contains("NaN"), "{line}: {shown}");
            }
        }
        assert!(answers > 3_000, "{answers}");
        assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
    }
}
