//! Loops that end. Nothing can stop a shader once the graphics card runs it: one endless loop freezes the whole desktop until the
//! driver gives up after ten seconds and resets the card. GLSL has no recursion, so counting the turns of every loop is enough.
use crate::tokens::{Token, is_name, tokens, value};
use std::collections::HashMap;

/// Turns of all loops together, for one pixel. A long ray march takes a few thousand.
const TURNS: u32 = 100_000;
/// A loop with fixed bounds may stay as it is up to this many turns, so that the driver can still unroll it.
const SHORT: f64 = 1024.0;
/// And up to this many together with the loops around it.
const SHORT_NESTED: f64 = 65536.0;

/// Declares the counter. Goes before the shader's own code.
pub fn prelude() -> String {
    format!("highp int _left={TURNS};bool _go(){{return --_left>0;}}")
}

/// The source with a counter in every loop that isn't plainly short. Lines stay where they are.
pub fn guard(source: &str) -> Result<String, String> {
    let all = tokens(source);
    let constants = constants(&all);
    let mut inserts: Vec<(usize, &str)> = vec![];
    // Short loops around the current place: where they end, and their turns multiplied.
    let mut around: Vec<(usize, f64)> = vec![];
    for (i, t) in all.iter().enumerate() {
        around.retain(|a| a.0 > i);
        if t.text != "for" && t.text != "while" {
            continue;
        }
        let odd = || format!("line {}: this “{}” loop can't be checked. Write it out in full, without a macro for a part of it", line(source, t.at), t.text);
        let open = i + 1;
        let close = matching(&all, open).ok_or_else(odd)?;
        let (from, to) = if t.text == "while" {
            (open, close)
        } else {
            let mut depth = 0;
            let mut semicolons = (open..close).filter(|&k| {
                match all[k].text {
                    "(" | "[" => depth += 1,
                    ")" | "]" => depth -= 1,
                    _ => {}
                }
                all[k].text == ";" && depth == 1
            });
            let (Some(a), Some(b)) = (semicolons.next(), semicolons.next()) else { return Err(odd()) };
            let turns = turns(&all[open + 1..a], &all[a + 1..b], &all[b + 1..close], &constants);
            let nested = turns.map(|n| n * around.last().map_or(1.0, |a| a.1));
            let end = body_end(&all, close + 1);
            if let Some(n) = nested
                && turns.is_some_and(|n| n <= SHORT)
                && n <= SHORT_NESTED
                && !changes(&all[close + 1..end], counter(&all[open + 1..a]))
            {
                around.push((end, n));
                continue;
            }
            (a, b)
        };
        let condition = &all[from + 1..to];
        if condition.len() > 2 && is_name(condition[0].text) && is_name(condition[1].text) {
            return Err(format!("line {}: a loop can't declare a variable in its condition here", line(source, t.at)));
        }
        let start = all[from].at + 1;
        if condition.is_empty() {
            inserts.push((start, "_go()"));
        } else {
            inserts.push((start, "_go()&&("));
            inserts.push((all[to].at, ")"));
        }
    }
    inserts.sort_by_key(|i| i.0);
    let (mut out, mut at) = (String::with_capacity(source.len() + inserts.len() * 8), 0);
    for (place, text) in inserts {
        out += &source[at..place];
        out += text;
        at = place;
    }
    Ok(out + &source[at..])
}

pub fn line(source: &str, at: usize) -> usize {
    source[..at].matches('\n').count() + 1
}

/// The `)` or `}` that closes the bracket at `open`, in the same preprocessor line or in the same ordinary code.
fn matching(all: &[Token], open: usize) -> Option<usize> {
    let (o, c) = match all.get(open)?.text {
        "(" => ("(", ")"),
        "{" => ("{", "}"),
        _ => return None,
    };
    let mut depth = 0;
    for (i, t) in all.iter().enumerate().skip(open) {
        if t.directive != all[open].directive {
            if all[open].directive > 0 {
                return None;
            }
            continue;
        }
        if t.text == o {
            depth += 1;
        } else if t.text == c {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn body_end(all: &[Token], start: usize) -> usize {
    if all.get(start).is_some_and(|t| t.text == "{") {
        return matching(all, start).unwrap_or(all.len());
    }
    let mut i = start;
    while i < all.len() && all[i].text != ";" {
        // The brackets of a loop or call inside, whose semicolons don't end this one. A block ends it.
        i = if matches!(all[i].text, "(" | "{") {
            let end = matching(all, i).unwrap_or(all.len());
            if all[i].text == "{" {
                return end;
            }
            end
        } else {
            i + 1
        };
    }
    i
}

/// `#define STEPS 64` and `const int STEPS = 64;`
fn constants<'a>(all: &[Token<'a>]) -> HashMap<&'a str, f64> {
    let mut out = HashMap::new();
    for (i, w) in all.windows(4).enumerate() {
        if w[0].text == "define" && w[0].directive > 0 && w[3].directive != w[0].directive && let Some(v) = value(w[2].text) {
            out.insert(w[1].text, v);
        }
        if w[0].text == "=" && w[2].text == ";" && i >= 3 && all[i - 3..i].iter().any(|t| t.text == "const") && let Some(v) = value(w[1].text) {
            out.insert(all[i - 1].text, v);
        }
    }
    // Defined twice, with `#if` around it perhaps: no longer a constant to rely on.
    let define = |n: &str| all.windows(2).filter(|w| w[0].text == "define" && w[1].text == n).count();
    out.retain(|n, _| define(n) <= 1);
    out
}

fn counter<'a>(init: &[Token<'a>]) -> &'a str {
    init.iter().position(|t| t.text == "=").and_then(|i| init.get(i.checked_sub(1)?)).map_or("", |t| t.text)
}

/// How often `for (int i = 0; i < 64; i++)` turns, when its three parts are as plain as that.
fn turns(init: &[Token], condition: &[Token], step: &[Token], constants: &HashMap<&str, f64>) -> Option<f64> {
    let number = |t: &[Token]| match t {
        [n] => value(n.text).or_else(|| constants.get(n.text).copied()),
        [sign, n] if sign.text == "-" => value(n.text).or_else(|| constants.get(n.text).copied()).map(|v| -v),
        _ => None,
    };
    let name = counter(init);
    let equals = init.iter().position(|t| t.text == "=")?;
    let start = number(&init[equals + 1..])?;
    let [left, compare, end @ ..] = condition else { return None };
    let end = number(end)?;
    let by = match step {
        [a, b] if a.text == name && b.text == "++" || a.text == "++" && b.text == name => 1.0,
        [a, b] if a.text == name && b.text == "--" || a.text == "--" && b.text == name => -1.0,
        [a, op, n @ ..] if a.text == name && op.text == "+=" => number(n)?,
        [a, op, n @ ..] if a.text == name && op.text == "-=" => -number(n)?,
        _ => return None,
    };
    let forward = match compare.text {
        "<" | "<=" => true,
        ">" | ">=" => false,
        _ => return None,
    };
    let turns = ((end - start) / by).ceil() + 1.0;
    (left.text == name && by != 0.0 && forward == (by > 0.0) && turns.is_finite()).then_some(turns.max(1.0))
}

/// Whether the body assigns to its own counter.
fn changes(body: &[Token], name: &str) -> bool {
    body.iter().enumerate().any(|(i, t)| {
        let next = body.get(i + 1).map_or("", |t| t.text);
        let before = i.checked_sub(1).map_or("", |b| body[b].text);
        t.text == name && (matches!(next, "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "++" | "--") || matches!(before, "++" | "--"))
    })
}

#[cfg(test)]
mod tests {
    use super::guard;

    #[test]
    fn short_loops_stay_as_they_are() {
        for s in [
            "for (int i = 0; i < 64; i++) { a += b[i]; }",
            "const int STEPS = 90;\n#define N 5\nfor (int i = 0; i < STEPS; ++i) for (float j = 1.; j <= 2.5; j += .5) { x(); } for(int k=N;k>-N;k-=1);",
            "// while(true)\n/* for(;;) */ int format = 1;",
        ] {
            assert_eq!(guard(s).unwrap(), s);
        }
    }

    #[test]
    fn everything_else_gets_a_counter() {
        for (s, want) in [
            ("while(true){}", "while(_go()&&(true)){}"),
            ("for(;;){}", "for(;_go();){}"),
            ("do { x++; } while (x < f(1, 2));", "do { x++; } while (_go()&&(x < f(1, 2)));"),
            ("for(int i=0;i<n;i++) x();", "for(int i=0;_go()&&(i<n);i++) x();"),
            ("for(int i=0;i<9;i++){ i=0; }", "for(int i=0;_go()&&(i<9);i++){ i=0; }"),
            ("for(int i=0;i<9;i++) i--;", "for(int i=0;_go()&&(i<9);i++) i--;"),
            ("for(int i=0;i<9;i--){}", "for(int i=0;_go()&&(i<9);i--){}"),
            ("for(int i=0;i<9;i+=0){}", "for(int i=0;_go()&&(i<9);i+=0){}"),
            ("for(int i=0;i<5000;i++){}", "for(int i=0;_go()&&(i<5000);i++){}"),
            ("#define LOOP(n) for(int i=0;i<n;i++)\nLOOP(9){}", "#define LOOP(n) for(int i=0;_go()&&(i<n);i++)\nLOOP(9){}"),
            ("#if A\n#define N 4\n#else\n#define N 9999\n#endif\nfor(int i=0;i<N;i++){}", "#if A\n#define N 4\n#else\n#define N 9999\n#endif\nfor(int i=0;_go()&&(i<N);i++){}"),
        ] {
            assert_eq!(guard(s).unwrap(), want);
        }
        // Three short loops inside each other are a long one: the innermost gets the counter.
        let nested = guard("for(int i=0;i<1000;i++)for(int j=0;j<1000;j++)for(int k=0;k<1000;k++){}").unwrap();
        assert_eq!(nested.matches("_go()").count(), 2, "{nested}");
    }

    #[test]
    fn what_it_cannot_read_is_refused() {
        for s in ["#define LOOP while(\nLOOP true){}", "for(int i=0)", "while true {}", "for(int i=0;bool b=true;){}", "x\nfor"] {
            assert!(guard(s).is_err(), "{s}");
        }
        assert!(guard("x;\ny;\nfor").unwrap_err().starts_with("line 3:"));
    }
}
