//! Just enough GLSL to find loops and names: words and signs with their place in the text.
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Token<'a> {
    pub text: &'a str,
    pub at: usize,
    /// Number of the preprocessor line it belongs to, 0 for ordinary code.
    pub directive: usize,
}

pub fn tokens(source: &str) -> Vec<Token<'_>> {
    let b = source.as_bytes();
    let (mut i, mut out) = (0, vec![]);
    let (mut directive, mut directives, mut line_start) = (0, 0, true);
    while i < b.len() {
        let rest = &b[i..];
        let end = match rest[0] {
            b'\n' => {
                // A backslash at the end of the line goes on with the next one.
                if !source[..i].trim_end_matches('\r').ends_with('\\') {
                    (directive, line_start) = (0, true);
                }
                i += 1;
                continue;
            }
            c if c.is_ascii_whitespace() || c == b'\\' => {
                i += 1;
                continue;
            }
            b'/' if rest.starts_with(b"//") => {
                i += rest.iter().position(|c| *c == b'\n').unwrap_or(rest.len());
                continue;
            }
            b'/' if rest.starts_with(b"/*") => {
                i += source[i + 2..].find("*/").map_or(rest.len(), |n| n + 4);
                continue;
            }
            b'#' if line_start => {
                directives += 1;
                directive = directives;
                1
            }
            c if c.is_ascii_alphabetic() || c == b'_' => word(rest),
            c if c.is_ascii_digit() || (c == b'.' && rest.get(1).is_some_and(u8::is_ascii_digit)) => number(rest),
            _ if TWO.iter().any(|t| rest.starts_with(t.as_bytes())) => 2,
            _ => source[i..].chars().next().map_or(1, char::len_utf8),
        };
        line_start = false;
        out.push(Token { text: &source[i..i + end], at: i, directive });
        i += end;
    }
    out
}

const TWO: [&str; 14] = ["++", "--", "+=", "-=", "*=", "/=", "%=", "==", "!=", "<=", ">=", "&&", "||", "##"];

fn word(b: &[u8]) -> usize {
    b.iter().position(|c| !c.is_ascii_alphanumeric() && *c != b'_').unwrap_or(b.len())
}

fn number(b: &[u8]) -> usize {
    let hex = b.starts_with(b"0x") || b.starts_with(b"0X");
    (1..b.len())
        .find(|&i| {
            let sign_of_exponent = !hex && matches!(b[i], b'+' | b'-') && matches!(b[i - 1], b'e' | b'E');
            !(b[i].is_ascii_alphanumeric() || b[i] == b'.' || sign_of_exponent)
        })
        .unwrap_or(b.len())
}

/// The value of a number as written in GLSL: `64`, `1.`, `0.5f`, `10u`.
pub fn value(text: &str) -> Option<f64> {
    text.trim_end_matches(['f', 'F', 'u', 'U']).parse().ok()
}

pub fn is_name(text: &str) -> bool {
    word(text.as_bytes()) == text.len() && text.as_bytes().first().is_some_and(|c| !c.is_ascii_digit())
}

const TYPES: [&str; 20] = [
    "float", "int", "uint", "bool", "vec2", "vec3", "vec4", "ivec2", "ivec3", "ivec4", "uvec2", "uvec3", "uvec4", "bvec2", "bvec3", "bvec4", "mat2",
    "mat3", "mat4", "void",
];

/// Names the shader defines itself outside any function, and all its macros. The host must not declare them again.
pub fn declared<'a>(all: &[Token<'a>]) -> HashSet<&'a str> {
    let (mut out, mut depth, mut statement) = (HashSet::new(), 0i32, false);
    for (i, t) in all.iter().enumerate() {
        if t.directive > 0 {
            if t.text == "define" && let Some(name) = all.get(i + 1) {
                out.insert(name.text);
            }
            continue;
        }
        match t.text {
            "(" | "{" | "[" => depth += 1,
            ")" | "}" | "]" => depth -= 1,
            _ => {}
        }
        if depth != 0 || t.text == ")" {
            continue;
        }
        let before = i.checked_sub(1).map(|n| all[n].text).unwrap_or_default();
        if TYPES.contains(&t.text) || t.text.starts_with("sampler") {
            statement = true;
        } else if statement && is_name(t.text) && (TYPES.contains(&before) || before.starts_with("sampler") || before == "," || before == "]") {
            out.insert(t.text);
        } else if t.text == ";" || t.text == "}" {
            statement = false;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(s: &str) -> Vec<&str> {
        tokens(s).iter().map(|t| t.text).collect()
    }

    #[test]
    fn splits_code_and_skips_comments() {
        assert_eq!(texts("a+=1.5e-3/*x*/;// for(\ni++ >= .5"), ["a", "+=", "1.5e-3", ";", "i", "++", ">=", ".5"]);
        assert_eq!(texts("/* never closed for("), [""; 0]);
        assert_eq!(texts("é for"), ["é", "for"]);
        let t = tokens("#define A \\\n  b\nc");
        assert_eq!(t.iter().map(|t| (t.text, t.directive)).collect::<Vec<_>>(), [("#", 1), ("define", 1), ("A", 1), ("b", 1), ("c", 0)]);
    }

    #[test]
    fn knows_what_a_shader_declares() {
        let t = tokens("#define time iTime\nconst float scale = 2., other = f(3.);\nfloat dim(vec2 fg){ float accent = 1.; return accent; }\nvec3 list[2];\nvoid main(){}");
        let mut d: Vec<_> = declared(&t).into_iter().collect();
        d.sort();
        assert_eq!(d, ["dim", "list", "main", "other", "scale", "time"]);
    }
}
