//! Turns what a plugin sends into what the launcher shows. Everything is checked and all text is cleaned here.
use crate::host::Plugin;
use crate::manifest::Permissions;
use launcher_core::entry::clean;
use launcher_core::{Action, Block, Icon, Item, Kind, Line, Span, Tone};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// The arguments of one call.
pub struct Args<'a> {
    pub name: &'a str,
    pub list: &'a [Value],
}

impl Args<'_> {
    pub fn get(&self, i: usize) -> Option<&Value> {
        self.list.get(i).filter(|v| !v.is_null())
    }
    pub fn text(&self, i: usize, what: &str) -> Result<String, String> {
        self.get(i).and_then(plain).ok_or_else(|| format!("{}: the {what} must be text", self.name))
    }
    pub fn number(&self, i: usize, what: &str) -> Result<f64, String> {
        self.get(i).and_then(Value::as_f64).ok_or_else(|| format!("{}: the {what} must be a number", self.name))
    }
    /// A table or object with named fields. Unknown ones are an error, so that a typing mistake is noticed.
    pub fn options<T: DeserializeOwned + Default>(&self, i: usize) -> Result<T, String> {
        self.get(i).map_or_else(|| Ok(T::default()), |v| object(v).map_err(|e| format!("{}: {e}", self.name)))
    }
}

/// Text, or a number or true and false as text.
pub fn plain(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(_) | Value::Bool(_) => Some(v.to_string()),
        _ => None,
    }
}

pub fn object<T: DeserializeOwned>(v: &Value) -> Result<T, String> {
    // Serde would also fill the fields from a list, in their order.
    if !v.is_object() {
        return Err(format!("this must have named fields, not be {}", clean(&v.to_string()).chars().take(50).collect::<String>()));
    }
    T::deserialize(v).map_err(|e| in_words(&e.to_string()))
}

/// What a library says about a wrong name, for somebody who doesn't write Rust.
pub fn in_words(error: &str) -> String {
    let name = |start: &str| error.strip_prefix(start)?.split_once('`');
    if let Some((name, _)) = name("missing field `") {
        return format!("“{}” is missing", clean(name));
    }
    if let Some((name, rest)) = name("unknown field `") {
        let known: Vec<&str> = rest.split('`').skip(1).step_by(2).collect();
        let known = if known.is_empty() { "nothing".into() } else { known.join(", ") };
        return format!("“{}” isn't known here. Known are: {known}", clean(name));
    }
    error.into()
}

/// An empty table in Lua looks the same whether it is a list or not.
pub fn list(v: &Value) -> Option<&[Value]> {
    match v {
        Value::Array(a) => Some(a),
        Value::Object(o) if o.is_empty() => Some(&[]),
        _ => None,
    }
}

/// For fields of a struct: text, numbers and nothing.
pub fn any_text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let v = Value::deserialize(d)?;
    if v.is_null() { Ok(String::new()) } else { plain(&v).ok_or_else(|| serde::de::Error::custom("this must be text")) }
}

pub fn tone(v: Option<&Value>) -> Result<Tone, String> {
    let Some(v) = v else { return Ok(Tone::Normal) };
    Tone::deserialize(v).map_err(|_| "a tone is normal, dim, accent, good, warn, error or info".into())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Piece {
    #[serde(deserialize_with = "any_text")]
    text: String,
    #[serde(default)]
    tone: Option<Value>,
    #[serde(default)]
    bold: bool,
}

/// The lines of one text, or the rows of a table. Each takes far more memory here than in the message.
pub const LINES: usize = 5000;
/// The cells of a row.
const CELLS: usize = 100;

/// Text, or a list of pieces: { "plain", { text = "green", tone = "good", bold = true } }.
pub fn lines(v: &Value, base: Tone) -> Result<Vec<Line>, String> {
    let long = || format!("a text can have {LINES} lines at most. Show the part that matters");
    if let Some(text) = plain(v) {
        if text.lines().nth(LINES).is_some() {
            return Err(long());
        }
        let mut all: Vec<Line> = text.lines().map(|l| Line::toned(l, base)).collect();
        if all.is_empty() {
            all.push(Line::plain(""));
        }
        return Ok(all);
    }
    let wrong = "text must be text, or a list of pieces such as { text = \"good\", tone = \"good\" }";
    let mut all = vec![Line::default()];
    let pieces = list(v).ok_or(wrong)?;
    if pieces.len() > LINES {
        return Err(long());
    }
    for piece in pieces {
        let (text, tone, bold) = match plain(piece) {
            Some(t) => (t, base, false),
            None => {
                let p: Piece = object(piece)?;
                (p.text, if p.tone.is_some() { tone(p.tone.as_ref())? } else { base }, p.bold)
            }
        };
        for (i, part) in text.split('\n').enumerate() {
            if i > 0 {
                all.push(Line::default());
            }
            if all.len() > LINES {
                return Err(long());
            }
            let text = clean(part);
            if !text.is_empty() {
                all.last_mut().expect("never empty").0.push(Span { text, tone, bold });
            }
        }
    }
    Ok(all)
}

pub fn cells(v: &Value) -> Option<Vec<String>> {
    let text = |v: &Value| if v.is_null() { Some(String::new()) } else { plain(v).map(|t| clean(&t)) };
    list(v).filter(|l| l.len() <= CELLS)?.iter().map(text).collect()
}

/// A block of the log from the arguments of `out.<kind>`.
pub fn block(kind: &str, args: &Args, plugin: &Plugin, private: bool) -> Result<Block, String> {
    let wrong = |e: &str| format!("{}: {e}", args.name);
    Ok(match kind {
        "text" => {
            let text = args.get(0).ok_or_else(|| wrong("there is no text"))?;
            Block::Text(lines(text, tone(args.get(1))?).map_err(|e| wrong(&e))?)
        }
        "grid" => {
            let text = args.get(0).ok_or_else(|| wrong("there is no text"))?;
            Block::Output(lines(text, tone(args.get(1))?).map_err(|e| wrong(&e))?)
        }
        "big" => Block::Big(clean(&args.text(0, "text")?)),
        "progress" => {
            let value = args.number(0, "value")? as f32;
            let label = if args.get(1).is_some() { clean(&args.text(1, "label")?) } else { String::new() };
            Block::Progress { value: if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 }, label }
        }
        "table" => {
            let empty = json!([]);
            let head = cells(args.get(0).unwrap_or(&empty)).ok_or_else(|| wrong("the head must be a list of texts"))?;
            let rows =
                args.get(1).and_then(list).filter(|r| r.len() <= LINES).and_then(|r| r.iter().map(cells).collect::<Option<Vec<_>>>());
            Block::Table {
                head,
                rows: rows.ok_or_else(|| {
                    wrong(&format!("the rows must be a list of lists of texts, {LINES} rows and {CELLS} columns at most"))
                })?,
            }
        }
        "list" => Block::List(items_of(args.get(0).unwrap_or(&Value::Null), plugin, private).map_err(|e| wrong(&e))?),
        _ => return Err(format!("there is no block “{}”", clean(kind))),
    })
}

/// A search result or a row of a list, as a plugin writes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    #[serde(deserialize_with = "any_text")]
    title: String,
    #[serde(default, deserialize_with = "any_text")]
    subtitle: String,
    #[serde(default, deserialize_with = "any_text")]
    id: String,
    score: Option<f64>,
    run: Option<Value>,
    copy: Option<String>,
    open: Option<String>,
    data: Option<Value>,
    #[serde(default)]
    more: Option<Value>,
}

/// { "todo", "done", "3" }: one of the plugin's own commands.
pub fn words(v: &Value) -> Result<Vec<String>, String> {
    cells(v).filter(|w| !w.is_empty()).ok_or_else(|| "run is a list: { \"todo\", \"done\", \"3\" }".into())
}
fn todo(plugin: &str, one: Value, private: bool) -> Value {
    let mut action = json!({ "plugin": plugin, "do": one });
    if private {
        action["private"] = true.into();
    }
    action
}
/// Enter starts this command, on something that isn't a list.
pub fn start(plugin: &Plugin, words: &[String], private: bool) -> Action {
    Action::Activate(todo(&plugin.id, json!({ "run": words }), private))
}

/// The results of a search or the rows of a list. A result never runs a line in the prompt: its title could say one thing and the
/// line do another. It can only start the plugin's own commands, copy, or open a link, and the last two need permission.
/// `private`: what a row does later must not reach the disk either.
pub fn items_of(v: &Value, plugin: &Plugin, private: bool) -> Result<Vec<Item>, String> {
    let none = Permissions::default();
    items(v, &plugin.id, plugin.name(), plugin.manifest.as_ref().map_or(&none, |m| &m.permissions), private)
}

fn items(v: &Value, plugin: &str, name: &str, may: &Permissions, private: bool) -> Result<Vec<Item>, String> {
    if v.is_null() {
        return Ok(vec![]);
    }
    let all = list(v).ok_or("the results must be a list")?;
    let action = |r: &Row| -> Result<Option<Value>, String> {
        let one = match (&r.run, &r.copy, &r.open, &r.data) {
            (Some(run), None, None, None) => json!({ "run": words(run)? }),
            // Said now, and not only when somebody presses Enter.
            (None, Some(text), None, None) => may.asked("copy").map(|()| json!({ "copy": text }))?,
            (None, None, Some(link), None) => may.asked("open").map(|()| json!({ "open": link }))?,
            (None, None, None, Some(data)) => json!({ "data": data }),
            (None, None, None, None) => return Ok(None),
            _ => return Err("a result does one thing: run, copy, open or data".into()),
        };
        Ok(Some(todo(plugin, one, private)))
    };
    let make = |v: &Value| {
        let r: Row = match plain(v) {
            Some(title) => Row {
                title,
                subtitle: String::new(),
                id: String::new(),
                score: None,
                run: None,
                copy: None,
                open: None,
                data: None,
                more: None,
            },
            None => object(v)?,
        };
        let title = clean(&r.title);
        let mut more = vec![];
        for m in r.more.as_ref().and_then(list).unwrap_or_default().iter().take(20) {
            let m: Row = object(m)?;
            more.push((clean(&m.title), Action::Activate(action(&m)?.ok_or("each of “more” needs run, copy, open or data")?)));
        }
        let subtitle = clean(&r.subtitle);
        Ok(Item {
            id: format!("plugin:{plugin}:{}", clean(if r.id.is_empty() { &title } else { &r.id })),
            // Whose result it is, always.
            subtitle: if subtitle.is_empty() { name.into() } else { format!("{subtitle} · {name}") },
            title,
            icon: Icon::Builtin("plugin".into()),
            kind: Kind::Plugin,
            matched: vec![],
            score: r.score.filter(|s| s.is_finite()).unwrap_or(500.0).clamp(0.0, 900.0) as i32,
            action: Action::Activate(action(&r)?.unwrap_or(Value::Null)),
            more,
            choice: launcher_core::Choice::Free, // The host says so. A plugin that names one gets an error, see `Row`.
            provider: crate::ID.into(),
        })
    };
    all.iter().take(1000).map(make).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_pieces() {
        let l = lines(&json!(["a\x1b[31m ", { "text": "b\nc", "tone": "good", "bold": true }, 5]), Tone::Dim).unwrap();
        assert_eq!(l.iter().map(Line::text).collect::<Vec<_>>(), ["a[31m b", "c5"]);
        assert_eq!((l[0].0[0].tone, l[0].0[1].tone, l[1].0[0].bold), (Tone::Dim, Tone::Good, true));
        assert_eq!(lines(&json!(""), Tone::Dim).unwrap().len(), 1);
        for bad in [json!({"a": 1}), json!(null), json!([[1]]), json!([{"text": "x", "tone": "loud"}]), json!([{"txt": "x"}])] {
            assert!(lines(&bad, Tone::Normal).is_err(), "{bad}");
        }
    }

    #[test]
    fn results_cannot_run_lines() {
        let none = Permissions::default();
        let one = |v: Value| items(&json!([v]), "p", "Plug", &none, false);
        let i = &one(json!({ "title": "Firefox\n", "score": 1e9, "run": ["todo", "&& $ rm"] })).unwrap()[0];
        assert_eq!((i.title.as_str(), i.score, i.subtitle.as_str()), ("Firefox", 900, "Plug"));
        assert_eq!(i.action, Action::Activate(json!({ "plugin": "p", "do": { "run": ["todo", "&& $ rm"] } })));
        assert_eq!(one(json!("just text")).unwrap()[0].title, "just text");
        for bad in [
            json!({ "title": "x", "run": "todo" }),
            json!({ "title": "x", "fill": "$ rm" }),
            json!({ "title": "x", "copy": "a", "open": "b" }),
            json!({ "copy": "a" }),
            json!(null),
        ] {
            assert!(one(bad.clone()).is_err(), "{bad}");
        }
        // How sure Enter has to be, and what a result is, the host decides alone.
        for (name, value) in [("choice", "free"), ("choice", "careful"), ("kind", "app"), ("provider", "apps")] {
            assert!(one(json!({ "title": "x", name: value })).unwrap_err().contains(name), "{name}");
        }
        assert!(items(&json!({}), "p", "P", &none, false).unwrap().is_empty() && items(&json!("x"), "p", "P", &none, false).is_err());
        assert!(one(json!({ "title": "x", "copy": "a" })).unwrap_err().contains("[permissions.copy]"));
    }
}
