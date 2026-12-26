//! What a plugin hands over: text, numbers and lists, as loosely as Kolahal takes them.
use serde_json::Value;

/// How much memory the values of one call may take, about. Rust's allocations aren't counted by the language, and when they reach the limit of
/// the whole process, it ends without a word.
pub const MOST: usize = 24 << 20;
pub const LARGE: &str = "this is too large";
/// One value, and one table with a few names.
pub const VALUE: usize = 32;
pub const OBJECT: usize = 700;
/// The memory that this JSON takes as values, or a little more.
pub fn weigh(json: &[u8]) -> usize {
    let one = |b: &u8| match b {
        b'{' => OBJECT,
        b'[' | b',' => VALUE,
        _ => 1,
    };
    json.iter().map(one).sum()
}

/// None for nothing.
pub fn some(v: &Value) -> Option<&Value> {
    (!v.is_null()).then_some(v)
}
/// As text, as `tostring` shows it. Nothing is an empty text, and a list or a table is JSON.
pub fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}
/// A number, or a text that is one.
pub fn number(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()).filter(|n| n.is_finite())
}
/// A time in seconds, near enough to today that adding and taking away works.
pub fn time(v: &Value) -> Option<f64> {
    number(v).map(|n| n.clamp(-1e12, 1e12).floor())
}
/// The list, or an empty one. A table without anything in it is both a list and an object in Lua.
pub fn items(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
/// One row of a table. In Lua `{ "Mon", nil, 3 }` has a hole, and `{ "Mon", 42, color = "good" }` has names too: both arrive with the
/// numbers as keys.
pub fn cells(row: &Value, most: usize) -> Vec<Value> {
    match row {
        Value::Array(a) => a.iter().take(most).cloned().collect(),
        Value::Object(o) => {
            let mut all = vec![];
            for (k, v) in o {
                if let Some(n) = k.parse::<usize>().ok().filter(|n| (1..=most).contains(n)) {
                    all.resize(all.len().max(n), Value::Null);
                    all[n - 1] = v.clone();
                }
            }
            all
        }
        _ => vec![],
    }
}
/// A field by its name, or by its place in the list: `{ label = "Undo", args = "undo" }` and `{ "Undo", "undo" }`.
pub fn named<'a>(v: &'a Value, place: usize, name: &str) -> &'a Value {
    match v {
        Value::Array(a) => a.get(place).unwrap_or(&Value::Null),
        v => some(&v[name]).unwrap_or(&v[(place + 1).to_string()]),
    }
}

/// The words of a tap's `args`, as Kolahal's prompt splits them: at spaces, and what is in quotes is one word.
pub fn words(line: &str) -> Vec<String> {
    let (mut all, mut word, mut quote): (Vec<String>, Option<String>, Option<char>) = (vec![], None, None);
    for c in line.chars() {
        match (c, quote) {
            (c, Some(q)) if c == q => quote = None,
            ('"', None) if word.is_none() => {
                word = Some(String::new());
                quote = Some(c);
            }
            (c, None) if c.is_whitespace() => all.extend(word.take()),
            (c, _) => word.get_or_insert_default().push(c),
        }
    }
    all.extend(word);
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_come_in_many_ways() {
        assert_eq!(
            [json!(null), json!("a"), json!(3), json!(2.5), json!(true), json!([1])].map(|v| text(&v)),
            ["", "a", "3", "2.5", "true", "[1]"]
        );
        assert_eq!(
            [json!("12.5 "), json!(7), json!("x"), json!(null), json!("inf")].map(|v| number(&v)),
            [Some(12.5), Some(7.0), None, None, None]
        );
        assert_eq!(cells(&json!({ "1": "Mon", "3": 3, "color": "good", "999999999999": 1 }), 8), [json!("Mon"), json!(null), json!(3)]);
        assert_eq!((named(&json!(["a", "b"]), 1, "args"), named(&json!({ "args": "c" }), 1, "args")), (&json!("b"), &json!("c")));
        assert_eq!(words(r#"add "Water the plants" 3  x"y "#), ["add", "Water the plants", "3", "x\"y"]);
        assert_eq!(words("\"open end"), ["open end"]);
        assert!(words("  ").is_empty() && words("\"\"") == [""]);
    }
}
