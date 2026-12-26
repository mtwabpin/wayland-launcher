//! `lists`: the user's todos, notes, unread articles, reminders and dates, for a plugin that has the permission for them. The first three belong to
//! plugins that come with the launcher; what lies in their store is described at the top of their main files.
use crate::api::{LOADED, allowed};
use crate::host::Plugin;
use crate::manifest::time_of_day;
use crate::run::{Run, Stop};
use crate::values::{Args, any_text};
use crate::{db::Step, time};
use launcher_core::DueKind;
use launcher_core::entry::clean;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// Entries that one event may add or change.
const CHANGES: usize = 50;
const MOST: usize = 2000;
const TEXT: usize = 100_000;

type Answer = Result<Value, String>;

pub fn call(run: &mut Run, a: &Args) -> Result<Answer, Stop> {
    if let Err(e) = allowed(run, "lists") {
        return Ok(Err(e));
    }
    let answer = match a.name {
        "lists.todos" => stored(run, "todo", |db, id| db.all(id, "todo/")).map(|all| all.into_iter().map(todo).collect()),
        "lists.notes" => most(a, 0).and_then(|n| notes(run, n)),
        "lists.unread" => most(a, 0).and_then(|n| unread(run, n)),
        "lists.reminders" => reminders(run),
        "lists.events" => events(run, a)?,
        "lists.add" => count(run).and_then(|()| add(run, a)),
        "lists.done" => count(run).and_then(|()| done(run, a)),
        _ => Err(format!("there is no function {}", clean(a.name))),
    };
    if let Ok(v) = &answer {
        run.used.loaded += size(v);
        if run.used.loaded > LOADED {
            return Err(Stop::Flood);
        }
    }
    Ok(answer)
}

/// About as many bytes as it takes as JSON.
fn size(v: &Value) -> usize {
    match v {
        Value::String(s) => s.len() + 2,
        Value::Array(a) => a.iter().map(size).sum::<usize>() + 2,
        Value::Object(o) => o.iter().map(|(k, v)| k.len() + 4 + size(v)).sum::<usize>() + 2,
        _ => 8,
    }
}

fn most(a: &Args, i: usize) -> Result<usize, String> {
    if a.get(i).is_some() { Ok((a.number(i, "number of entries")?.max(0.0) as usize).min(MOST)) } else { Ok(100) }
}
fn count(run: &mut Run) -> Result<(), String> {
    crate::api::once_more(&mut run.used.entries, CHANGES, "entries")
}

/// One of the plugins that come with the launcher, if the user has it. Another plugin with the same name doesn't count.
fn owner(run: &Run, id: &str) -> Option<Arc<Plugin>> {
    let p = run.host.fresh(id).ok()??;
    (p.shipped && p.ready().is_ok()).then_some(p)
}

/// Rows of its store. Without the plugin there are none.
fn stored<T: Default>(run: &Run, id: &str, read: impl FnOnce(&Step, &str) -> Result<T, String>) -> Result<T, String> {
    let Some(owner) = owner(run, id) else { return Ok(T::default()) };
    run.host.keep_for(&run.plugin, "lists", &owner, false, |db| read(db, id))
}

fn fields(value: &str) -> Map<String, Value> {
    serde_json::from_str(value).unwrap_or_default()
}
/// These fields and no others: what the plugin adds to its entries later may not be for everybody.
fn pick(id: String, mut from: Map<String, Value>, names: &[&str]) -> Value {
    let mut all = Map::from_iter([("id".to_string(), Value::from(id))]);
    all.extend(names.iter().filter_map(|n| from.remove(*n).filter(|v| !v.is_null()).map(|v| (n.to_string(), v))));
    all.into()
}

fn todo((key, value): (String, String)) -> Value {
    let mut fields = fields(&value);
    fields.entry("tags").or_insert_with(|| json!([]));
    fields.entry("pin").or_insert(false.into());
    pick(key, fields, &["text", "due", "at", "done", "tags", "pin"])
}

/// The newest first.
fn newest(mut all: Vec<Value>, by: &str, most: usize) -> Value {
    let time = |v: &Value| v[by].as_f64().unwrap_or(0.0);
    all.sort_by(|a, b| time(b).total_cmp(&time(a)));
    all.truncate(most);
    all.into()
}

fn notes(run: &Run, most: usize) -> Answer {
    let all = stored(run, "notes", |db, id| db.all(id, "note/"))?;
    let all = all.into_iter().map(|(key, value)| pick(key, fields(&value), &["text", "changed", "pin"]));
    Ok(newest(all.collect(), "changed", most))
}

/// Articles that nobody has read, of the feeds that count.
fn unread(run: &Run, most: usize) -> Answer {
    type Rows = Vec<(String, Option<String>, Option<String>)>;
    let feeds: Rows = stored(run, "feeds", |db, id| {
        let more = |(key, feed): (String, String)| Ok((feed, db.get(id, &format!("news:{key}"))?, db.get(id, &format!("read:{key}"))?));
        db.all(id, "feed/")?.into_iter().map(more).collect()
    })?;
    let mut all = vec![];
    for (feed, news, read) in feeds {
        let (feed, read) = (fields(&feed), fields(read.as_deref().unwrap_or("{}")));
        if feed.get("quiet") == Some(&true.into()) || feed.get("off") == Some(&true.into()) {
            continue;
        }
        let name = ["name", "title", "url"].iter().find_map(|n| feed.get(*n)?.as_str().filter(|t| !t.is_empty())).unwrap_or_default();
        let news: Vec<Map<String, Value>> = news.and_then(|n| serde_json::from_str(&n).ok()).unwrap_or_default();
        for mut article in news {
            let id = article.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
            if !read.contains_key(&id) {
                article.insert("feed".into(), name.into());
                all.push(pick(id, article, &["feed", "title", "link", "text", "date"]));
            }
        }
    }
    Ok(newest(all, "date", most))
}

fn reminders(run: &Run) -> Answer {
    let engine = run.host.engine().upgrade().ok_or("the launcher is ending")?;
    run.host.permitted(&run.plugin, "lists")?;
    let all = engine.request("reminders", &Value::Null)?;
    let one = |v: &Value| {
        pick(v["id"].as_str().unwrap_or_default().into(), v.as_object().cloned().unwrap_or_default(), &["text", "at", "repeats"])
    };
    Ok(all.as_array().into_iter().flatten().take(MOST).map(one).collect())
}

/// What `agenda` shows for the next days, but only events: the others have functions of their own.
fn events(run: &mut Run, a: &Args) -> Result<Answer, Stop> {
    let days = match a.get(0).map(|_| a.number(0, "number of days")) {
        None => 7.0,
        Some(Ok(n)) => n.clamp(0.0, 366.0),
        Some(Err(e)) => return Ok(Err(e)),
    };
    let Some(engine) = run.host.engine().upgrade() else { return Ok(Err("the launcher is ending".into())) };
    let from = (time::now() * 1000.0) as i64;
    let all = run.slowly(move || engine.due(from, from + (days * 86_400_000.0) as i64))?;
    if let Err(e) = run.host.permitted(&run.plugin, "lists") {
        return Ok(Err(e)); // Taken away meanwhile.
    }
    let seconds = |ms: i64| Value::from(ms as f64 / 1000.0);
    let one = |d: launcher_core::Due| json!({ "id": d.id, "title": d.title, "from": seconds(d.from), "to": d.to.map(seconds), "whole_day": d.whole_day, "note": d.note, "source": d.source });
    Ok(Ok(all.into_iter().filter(|d| d.kind == DueKind::Event).take(MOST).map(one).collect()))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct Entry {
    #[serde(deserialize_with = "any_text")]
    text: String,
    due: Option<String>,
    at: Option<Value>,
    tags: Vec<String>,
    pin: bool,
    repeats: Option<String>,
}

fn add(run: &Run, a: &Args) -> Answer {
    let (kind, e): (String, Entry) = (a.text(0, "kind")?, a.options(1)?);
    let wrong = |why: &str| Err(format!("lists.add: {why}"));
    let text: String = e.text.lines().map(clean).collect::<Vec<_>>().join("\n");
    if text.trim().is_empty() || text.len() > TEXT {
        return wrong("this needs a text, 100 KB at most");
    }
    // A field that would do nothing is a mistake that somebody wants to know about.
    let unused = |names: &[(&str, bool)]| match names.iter().find(|n| n.1) {
        Some((name, _)) => Err(format!("lists.add: a {kind} has no “{name}”")),
        None => Ok(()),
    };
    match kind.as_str() {
        "todo" => {
            unused(&[("repeats", e.repeats.is_some())])?;
            if e.due.as_ref().is_some_and(|d| !time::is_day(d)) {
                return wrong("due is a day such as “2026-12-24”");
            }
            let at =
                e.at.as_ref().map(|v| v.as_str().filter(|t| time_of_day(t).is_some()).ok_or("lists.add: at is a time such as “18:30”"));
            let at = at.transpose()?;
            if at.is_some() && e.due.is_none() {
                return wrong("a todo with a time needs a day too");
            }
            let tag = |t: &String| {
                let mut chars = t.chars();
                t.chars().count() <= 24
                    && chars.next().is_some_and(char::is_alphabetic)
                    && chars.all(|c| c.is_alphanumeric() || "_-".contains(c))
            };
            if e.tags.len() > 8 || !e.tags.iter().all(tag) {
                return wrong("tags are words of letters and digits, 24 at most, and 8 of them");
            }
            let mut text: String = text.split('\n').collect::<Vec<_>>().join(" ").chars().take(1000).collect();
            if e.due.is_some() {
                text = format!("{}: {text}", run.plugin.signature()); // It ends in a notification, as below.
            }
            let tags: Vec<String> = e.tags.iter().map(|t| t.to_lowercase()).collect();
            let value = json!({ "text": text, "due": e.due, "at": at, "done": null, "tags": tags, "pin": e.pin });
            put(run, "todo", "todo", &value)
        }
        "note" => {
            unused(&[("due", e.due.is_some()), ("at", e.at.is_some()), ("tags", !e.tags.is_empty()), ("repeats", e.repeats.is_some())])?;
            put(run, "notes", "note", &json!({ "text": text, "changed": time::now() as i64, "pin": e.pin }))
        }
        "reminder" => {
            unused(&[("due", e.due.is_some()), ("tags", !e.tags.is_empty()), ("pin", e.pin)])?;
            let Some(at) = e.at.as_ref().and_then(Value::as_f64) else { return wrong("at is a time in seconds, as from time.now()") };
            let text: String = text.split('\n').collect::<Vec<_>>().join(" ").chars().take(500).collect();
            // It ends in a notification, which must say whose words these are.
            let text = format!("{}: {text}", run.plugin.signature());
            let engine = run.host.engine().upgrade().ok_or("the launcher is ending")?;
            run.host.permitted(&run.plugin, "lists")?;
            engine.request("reminders.add", &json!({ "text": text, "at": at, "repeats": e.repeats }))
        }
        _ => wrong("the kind is “todo”, “note” or “reminder”"),
    }
}

/// A new entry in the list of one of our plugins. It has the same limit for it as the user.
fn put(run: &Run, id: &str, list: &str, value: &Value) -> Answer {
    let missing = || format!("the plugin “{id}” isn't there. The user can type “plugin add {id}”");
    let owner = owner(run, id).ok_or_else(missing)?;
    let value = value.to_string();
    let key = run.host.keep_for(&run.plugin, "lists", &owner, true, |db| {
        db.room(id, None, list.len() + "/000000000000".len() + value.len())?;
        db.add(id, list, &value)
    })?;
    tell(run, id);
    Ok(key.into())
}

/// The plugin whose list it is hears of the change.
fn tell(run: &Run, id: &str) {
    launcher_core::lock(&run.host.changed).insert(id.into());
    run.host.bell.ring();
}

/// Tick a todo, or take that back. False: it was so already, or it isn't there any more.
fn done(run: &Run, a: &Args) -> Answer {
    let id = a.text(0, "id")?;
    let done = a.get(1).is_none_or(|v| *v != false);
    if !id.starts_with("todo/") {
        return Err("lists.done: this is for a todo, with its id from lists.todos()".into());
    }
    let Some(owner) = owner(run, "todo") else { return Ok(false.into()) };
    let changed = run.host.keep_for(&run.plugin, "lists", &owner, true, |db| {
        let Some(mut todo) = db.get("todo", &id)?.map(|v| fields(&v)) else { return Ok(false) };
        if todo.get("done").is_some_and(|d| !d.is_null()) == done {
            return Ok(false);
        }
        todo.insert("done".into(), if done { json!(time::now() as i64) } else { Value::Null });
        db.set("todo", &id, &Value::from(todo).to_string()).map(|()| true)
    })?;
    if changed {
        tell(run, "todo");
    }
    Ok(changed.into())
}
