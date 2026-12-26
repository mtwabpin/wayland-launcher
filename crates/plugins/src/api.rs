//! Answers what a plugin asks. The names are in `names`; every permission is checked here, each time.
use crate::db::Step;
use crate::run::{Run, Stop};
use crate::values::{Args, any_text, block, list, object, tone};
use crate::{exec, files, keys, later, lists, manifest, outside, pace, page, time};
use launcher_core::Event;
use launcher_core::entry::clean;
use launcher_http as http;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

/// Requests to the web, bytes from the web and from files, and so on, for one event.
pub const REQUESTS: usize = 50;
pub const LOADED: usize = 20 << 20;
const NOTIFICATIONS: usize = 5;
const LINKS: usize = 3;
const PROGRAMS: usize = 100;

/// Objects in one message, each of which takes about 600 bytes here, however short it is there.
const OBJECTS: usize = 50_000;

type Answer = Result<Value, String>;
/// The same as JSON text. What came from the web or the store as JSON stays that way: only the plugin has to read it, in its own memory.
type Json = Result<Vec<u8>, String>;

/// The outer error ends the run; the inner one goes to the plugin, at the line that asked.
pub fn answer(run: &mut Run, body: &[u8]) -> Result<Json, Stop> {
    if body.iter().filter(|b| **b == b'{').count() > OBJECTS {
        return Ok(Err(format!("this is more than {OBJECTS} objects or tables at a time")));
    }
    let Ok(Value::Array(mut args)) = serde_json::from_slice::<Value>(body) else {
        return Ok(Err("this request can't be read".into()));
    };
    if args.is_empty() {
        return Ok(Err("this request can't be read".into()));
    }
    let name = args.remove(0);
    let name = name.as_str().unwrap_or_default();
    let args = Args { name, list: &args };
    call(run, &args)
}

fn call(run: &mut Run, a: &Args) -> Result<Json, Stop> {
    run.costs(pace::price(a.name));
    let answer = match a.name {
        "http.json" => return Ok(web(run, a)?.and_then(|v| content(run, a, v))),
        "store.get" | "store.all" => return Ok(stored(run, a)),
        "http.request" | "http.get" | "http.post" => web(run, a)?,
        "exec" => program(run, a)?,
        "files.read" | "files.list" | "files.write" => file(run, a)?,
        "status" | "give" | "run" | "agenda.set" | "agenda.remove" => outside::call(run, a),
        "secrets.get" => keys::call(run, a),
        "device.battery" | "device.network" => device(run, a)?,
        name if name.starts_with("lists.") => lists::call(run, a)?,
        name if name.starts_with("schedule.") => later::call(run, a),
        name if name.starts_with("out.") => output(run, a),
        name if name.starts_with("page.") => page::call(run, name, a.list)?,
        name if name.starts_with("store.") => store(run, a),
        name if name.starts_with("time.") => clock(a),
        _ => simple(run, a),
    };
    Ok(answer.map(|v| serde_json::to_vec(&v).expect("JSON")))
}

/// A count that must stay below a limit.
pub fn once_more(count: &mut usize, limit: usize, what: &str) -> Result<(), String> {
    *count += 1;
    if *count > limit { Err(format!("not allowed: more than {limit} {what} at a time")) } else { Ok(()) }
}

pub fn allowed(run: &Run, id: &'static str) -> Result<(), String> {
    run.plugin.manifest.as_ref().ok_or("not allowed")?.permissions.check(&run.plugin.choice(), id)
}

fn simple(run: &mut Run, a: &Args) -> Answer {
    match a.name {
        "log" => {
            let lines = crate::values::lines(a.get(0).unwrap_or(&json!("nil")), tone(a.get(1))?)?;
            let text: Vec<String> = lines.iter().take(20).map(|l| l.text()).collect();
            if !run.screen.log(lines)? {
                text.iter().for_each(|t| run.note(t));
            }
        }
        "source" => {
            let name = a.text(0, "name")?;
            if let Some(m) = &run.plugin.manifest
                && let Some(header) = &m.kolahal
            {
                let file = header.module(&name, &m.main).ok_or("its @modules line doesn't name this one")?;
                return run.plugin.held()?.code(&file).map(Value::from);
            }
            if !manifest::is_word(&name) {
                return Err(format!("require: “{}” isn't the name of a file beside the main one, without its ending", clean(&name)));
            }
            let ending = if run.plugin.manifest.as_ref().is_some_and(|m| m.main.ends_with(".js")) { "js" } else { "lua" };
            return run.plugin.held()?.code(&format!("{name}.{ending}")).map(Value::from);
        }
        "copy" => {
            let text = a.text(0, "text")?;
            copy(run, &text)?;
        }
        "open" => {
            let link = a.text(0, "link")?;
            once_more(&mut run.used.links, LINKS, "links")?;
            open(run, &link)?;
        }
        "notify" => {
            allowed(run, "notify")?;
            once_more(&mut run.used.notes, NOTIFICATIONS, "notifications")?;
            let title: String = clean(&a.text(0, "title")?).chars().take(100).collect();
            let text = if a.get(1).is_some() { a.text(1, "text")? } else { String::new() };
            let text: Vec<String> = text.lines().take(10).map(|l| clean(l).chars().take(300).collect()).collect();
            // Always with the name of the plugin, so that it can't speak for somebody else.
            run.host.send(Event::Notify { title: format!("{}: {title}", run.plugin.signature()), text: text.join("\n"), buttons: vec![] });
        }
        "files.folders" => {
            allowed(run, "files")?;
            return Ok(run.plugin.choice().folders.iter().map(|f| Value::from(f.to_string_lossy())).collect());
        }
        _ => return Err(format!("there is no function {}", clean(a.name))),
    }
    Ok(Value::Null)
}

/// Not for a timer, an event or a search: then nobody expects that the browser opens, or that something else is in the clipboard.
fn by_hand(run: &Run, what: &str) -> Result<(), String> {
    if run.user.is_some() {
        Ok(())
    } else {
        Err(format!("“{what}” works only in what the user has started: a command, or a press on a page"))
    }
}
/// Also for a search result that copies.
pub fn copy(run: &Run, text: &str) -> Result<(), String> {
    allowed(run, "copy")?;
    by_hand(run, "copy")?;
    run.host.send(Event::Copy(copyable(text)));
    Ok(())
}
/// Without control characters: pasted into a terminal they would be keys.
pub fn copyable(text: &str) -> String {
    text.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect()
}
pub fn open(run: &mut Run, link: &str) -> Result<(), String> {
    allowed(run, "open")?;
    by_hand(run, "open")?;
    let activation = run.activation.clone();
    run.activation.token = None; // Works once.
    run.host.send(Event::Open { url: http::check_link(link)?, activation });
    Ok(())
}

fn output(run: &mut Run, a: &Args) -> Answer {
    let plugin = run.plugin.clone();
    if a.name == "out.set" {
        let number = a.number(0, "number")? as usize;
        let kind = a.text(1, "kind")?;
        let args = Args { name: &format!("out.{}", clean(&kind)), list: a.list.get(2..).unwrap_or_default() };
        return run.screen.set(number, block(&kind, &args, &plugin, run.private)?).map(|_| Value::Null);
    }
    let made = block(&a.name["out.".len()..], a, &plugin, run.private)?;
    run.screen.block(made).map(Value::from)
}

fn key(a: &Args, what: &str) -> Result<String, String> {
    let key = if a.name == "store.keys" && a.get(0).is_none() { String::new() } else { a.text(0, what)? };
    if key.len() > 200 { Err(format!("{}: the {what} is longer than 200 bytes", a.name)) } else { Ok(key) }
}

fn stored(run: &Run, a: &Args) -> Json {
    let id = run.plugin.id.as_str();
    if a.name == "store.get" {
        let key = key(a, "key")?;
        return run.host.keep(&run.plugin, false, |db| db.get(id, &key)).map(|v| v.unwrap_or_else(|| "null".into()).into_bytes());
    }
    let row = |(key, value): (String, String)| format!("{{\"key\":{},\"value\":{value}}}", Value::from(key));
    let list = format!("{}/", key(a, "list")?);
    let all: Vec<String> = run.host.keep(&run.plugin, false, |db| db.all(id, &list))?.into_iter().map(row).collect();
    Ok(format!("[{}]", all.join(",")).into_bytes())
}

fn store(run: &mut Run, a: &Args) -> Answer {
    let (id, key) = (run.plugin.id.as_str(), |what| key(a, what));
    let value = a.get(1).map(Value::to_string);
    let room = |db: &Step| match (a.name, &value) {
        ("store.set", Some(v)) => key("key").and_then(|key| db.room(id, Some(&key), key.len() + v.len())),
        ("store.add", Some(v)) => db.room(id, None, key("list")?.len() + "/000000000000".len() + v.len()),
        _ => Ok(()),
    };
    run.host.keep_after(&run.plugin, room, a.name != "store.keys", |db| match a.name {
        "store.set" => match &value {
            Some(v) => db.set(id, &key("key")?, v).map(|_| Value::Null),
            None => db.remove(id, &key("key")?).map(|_| Value::Null),
        },
        "store.remove" => db.remove(id, &key("key")?).map(Value::from),
        "store.keys" => db.keys(id, &key("start")?).map(|all| all.into_iter().map(Value::from).collect()),
        "store.add" => {
            let value = value.as_deref().ok_or("store.add: there is no value")?;
            db.add(id, &key("list")?, value).map(Value::from)
        }
        _ => Err(format!("there is no function {}", clean(a.name))),
    })
}

fn clock(a: &Args) -> Answer {
    let at = |i| if a.get(i).is_some() { a.number(i, "time") } else { Ok(time::now()) };
    let text = |i, what| if a.get(i).is_some() { a.text(i, what).map(Some) } else { Ok(None) };
    match a.name {
        "time.now" => Ok(time::now().into()),
        "time.format" => {
            let how = text(1, "format")?;
            time::format(at(0)?, how.as_deref().unwrap_or("%Y-%m-%d %H:%M"), text(2, "zone")?.as_deref()).map(Value::from)
        }
        "time.parts" => time::parts(at(0)?, text(1, "zone")?.as_deref()),
        "time.from" => time::from(a.get(0).unwrap_or(&Value::Null), text(1, "zone")?.as_deref()).map(Value::from),
        "time.parse" => time::parse(&a.text(0, "text")?, text(1, "zone")?.as_deref()).map(Value::from),
        _ => Err(format!("there is no function {}", clean(a.name))),
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct WebOptions {
    url: Option<String>,
    method: Option<String>,
    /// Added to the address, with every special character written as it must be.
    #[serde(deserialize_with = "texts")]
    query: BTreeMap<String, String>,
    #[serde(deserialize_with = "texts")]
    headers: BTreeMap<String, String>,
    body: Option<Value>,
    /// For sites that want a name and a password.
    auth: Option<Auth>,
    /// "30m", or seconds.
    cache: Option<Value>,
    timeout: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Auth {
    #[serde(default, deserialize_with = "any_text")]
    user: String,
    #[serde(default, deserialize_with = "any_text")]
    password: String,
}

fn texts<'de, D: serde::Deserializer<'de>>(d: D) -> Result<BTreeMap<String, String>, D::Error> {
    #[derive(Deserialize)]
    struct Text(#[serde(deserialize_with = "any_text")] String);
    // An empty list in Lua is also an empty table.
    let v = Value::deserialize(d)?;
    if list(&v).is_some_and(<[Value]>::is_empty) {
        return Ok(BTreeMap::new());
    }
    let map: BTreeMap<String, Text> = object(&v).map_err(serde::de::Error::custom)?;
    Ok(map.into_iter().map(|(k, v)| (k, v.0)).collect())
}

fn web(run: &mut Run, a: &Args) -> Result<Answer, Stop> {
    type Prepared = (http::Request, Option<(String, String)>, Option<u64>, Vec<String>);
    let prepare = |run: &mut Run| -> Result<Prepared, String> {
        allowed(run, "internet")?;
        let rules = run.plugin.manifest.as_ref().and_then(|m| m.permissions.internet.as_ref()).map(|i| i.hosts.clone()).unwrap_or_default();
        let post = a.name == "http.post";
        let mut o: WebOptions = a.options(if a.name == "http.request" { 0 } else { 1 + post as usize })?;
        if a.name != "http.request" {
            o.url = Some(a.text(0, "address")?);
        }
        if post {
            (o.method, o.body) = (Some("POST".into()), a.get(1).cloned());
        }
        let mut headers: Vec<(String, String)> = o.headers.into_iter().collect();
        let body = match o.body {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.into_bytes()),
            Some(v) => {
                if !headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("content-type")) {
                    headers.push(("Content-Type".into(), "application/json".into()));
                }
                Some(v.to_string().into_bytes())
            }
        };
        let age = match &o.cache {
            None => None,
            Some(Value::Number(n)) => n.as_f64().map(|n| n.max(0.0) as u64),
            Some(v) => Some(v.as_str().and_then(manifest::duration).ok_or("cache is a duration such as \"30m\"")?),
        };
        let method = o.method.unwrap_or_else(|| "GET".into()).to_ascii_uppercase();
        let timeout = Duration::from_secs_f64(o.timeout.filter(|t| t.is_finite()).unwrap_or(15.0).clamp(0.1, 60.0));
        let auth = o.auth.map(|a| (a.user, a.password));
        let url = http::with_query(&o.url.ok_or("http.request: there is no url")?, &o.query)?;
        Ok((
            http::Request { plugin: run.plugin.id.clone(), method: method.clone(), url, headers, body, timeout, limit: 0 },
            auth,
            age.filter(|_| method == "GET"),
            rules,
        ))
    };
    let (mut request, auth, age, mut rules) = match prepare(run) {
        Ok(p) => p,
        Err(e) => return Ok(Err(e)),
    };
    // What stands for a key of the user is another text in each run, so it is kept with one that is always the same.
    let key = keys::neutral(run, json!([request.url, request.headers, auth]).to_string());
    let saved = |age| run.host.keep(&run.plugin, false, |db| Ok(db.cached(&run.plugin.id, &key, age))).ok()?;
    let saved = age.and_then(saved).and_then(|s| serde_json::from_str::<Value>(&keys::again(run, s)).ok());
    let answer = match saved {
        Some(v) => v,
        None => {
            if let Err(e) = once_more(&mut run.used.requests, REQUESTS, "requests") {
                return Ok(Err(e));
            }
            let sent = match keys::fill(run, &mut request, auth, &mut rules)? {
                Ok(sent) => sent,
                Err(e) => return Ok(Err(e)),
            };
            request.timeout = request.timeout.min(run.left());
            let host = run.host.clone();
            let fetch = move || {
                let mut seen = vec![];
                (host.http.fetch_seen(&rules, &request, &mut seen), seen)
            };
            let (answer, seen) = run.slowly(fetch)?;
            let search = keys::Search::new(run, &sent, &seen)?;
            let answer = match answer.and_then(|a| search.readable(a)) {
                Ok(a) => a,
                Err(e) => {
                    run.used.offline |= !e.starts_with("not allowed");
                    return Ok(Err(search.hide(run, e)?));
                }
            };
            run.used.loaded += answer.body.len();
            if run.used.loaded > LOADED {
                return Err(Stop::Flood);
            }
            let ok = (200..300).contains(&answer.status);
            // Some sites repeat what they were sent, for example in an error.
            let headers = answer.headers.into_iter().map(|(n, v)| Ok((search.hide(run, n)?, search.hide(run, v)?)));
            let headers = headers.collect::<Result<BTreeMap<_, _>, Stop>>()?;
            let v = json!({ "status": answer.status, "ok": ok, "headers": headers, "body": search.hide(run, answer.body)? });
            // The address can hold what the user typed.
            let text = v.to_string();
            if age.is_some() && ok && !search.blind && !keys::doubtful(run, &text) {
                let text = keys::neutral(run, text);
                let disk = !run.private && !run.typing;
                // In memory it is only for this launcher, so the one in the other session needn't wait.
                let _ = run.host.keep(&run.plugin, disk, |db| {
                    db.cache(&run.plugin.id, &key, &text, disk);
                    Ok(())
                });
            }
            v
        }
    };
    Ok(Ok(answer))
}

/// Without a permission: how full the battery is and whether there is internet say nothing about anybody. Another part of the launcher knows it.
fn device(run: &Run, a: &Args) -> Result<Answer, Stop> {
    let Some(engine) = run.host.engine().upgrade() else { return Ok(Err("the launcher is ending".into())) };
    let (name, fields) = match a.name {
        "device.battery" => ("device.battery", ["level", "charging"]),
        _ => ("device.network", ["online", "metered"]),
    };
    let known = run.slowly(move || engine.request(name, &Value::Null))?.unwrap_or_default();
    // These and nothing else, such as the name of a network.
    let pick = || fields.into_iter().map(|f| (f.to_string(), known[f].clone())).collect::<serde_json::Map<_, _>>();
    Ok(Ok(if known.is_object() { pick().into() } else { Value::Null }))
}

/// The answer to `http.json`: only what is in it.
fn content(run: &mut Run, a: &Args, mut answer: Value) -> Json {
    let from = || a.text(0, "address").map(|u| clean(&u)).unwrap_or_default();
    if answer["ok"] != true {
        run.used.offline |= answer["status"].as_u64().is_some_and(|s| s >= 500 || s == 429);
        return Err(format!("{}: the answer was {}", from(), answer["status"]));
    }
    let Value::String(body) = answer["body"].take() else { return Err("the answer has no text".into()) };
    serde_json::from_str::<serde::de::IgnoredAny>(&body).map_err(|e| format!("{}: the answer isn't JSON: {e}", from()))?;
    Ok(body.into_bytes())
}

fn file(run: &mut Run, a: &Args) -> Result<Answer, Stop> {
    let check = || -> Result<(String, Vec<PathBuf>, String), String> {
        allowed(run, "files")?;
        let write = a.name == "files.write";
        if write && !run.plugin.manifest.as_ref().and_then(|m| m.permissions.files.as_ref()).is_some_and(|f| f.write) {
            return Err("not allowed: [permissions.files] in plugin.toml has no write = true".into());
        }
        // A page can be open for long, and the user makes a link meanwhile.
        if write && let Some(why) = run.host.unfit(&run.plugin) {
            return Err(format!("not allowed: {why}"));
        }
        let path = if a.name == "files.list" && a.get(0).is_none() { String::new() } else { a.text(0, "path")? };
        Ok((path, run.plugin.choice().folders, if write { a.text(1, "text")? } else { String::new() }))
    };
    let (path, folders, text) = match check() {
        Ok(p) => p,
        Err(e) => return Ok(Err(e)),
    };
    let name = a.name.to_string();
    // A folder on a slow disk or a network must not hold up the user's stop.
    let (answer, size) = run.slowly(move || match name.as_str() {
        "files.read" => {
            let read = files::read(&folders, &path);
            let size = read.as_ref().map_or(0, String::len);
            (read.map(Value::from), size)
        }
        "files.write" => (files::write(&folders, &path, &text).map(|_| Value::Null), 0),
        _ => {
            let found = files::list(&folders, &path);
            let size = found.as_ref().map_or(0, |f| f.len() * 100);
            let row = |f: files::Found| json!({ "name": f.name, "folder": f.folder, "size": f.size, "changed": f.changed });
            (found.map(|f| f.into_iter().map(row).collect()), size)
        }
    })?;
    run.used.loaded += size;
    if run.used.loaded > LOADED { Err(Stop::Flood) } else { Ok(answer) }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct ExecOptions {
    #[serde(deserialize_with = "any_text")]
    input: String,
    folder: Option<PathBuf>,
    timeout: Option<f64>,
}

fn program(run: &mut Run, a: &Args) -> Result<Answer, Stop> {
    let mut prepare = || -> Result<exec::Job, String> {
        allowed(run, "exec")?;
        let program = a.text(0, "program")?;
        let names = run.plugin.manifest.as_ref().and_then(|m| m.permissions.exec.as_ref()).map(|e| &e.programs);
        if !names.is_some_and(|n| n.contains(&program)) {
            return Err(format!("not allowed: {} isn't among the programs in plugin.toml", clean(&program)));
        }
        let args = a.get(1).map_or(Some(vec![]), |v| {
            list(v)?.iter().map(|v| v.as_str().map(String::from).or_else(|| v.is_number().then(|| v.to_string()))).collect()
        });
        let args: Vec<String> = args.ok_or("exec: the arguments must be a list of texts")?;
        if args.iter().any(|a| a.contains('\0')) {
            return Err("exec: an argument has a zero byte".into());
        }
        let o: ExecOptions = a.options(2)?;
        once_more(&mut run.used.programs, PROGRAMS, "programs")?;
        let timeout = Duration::from_secs_f64(o.timeout.filter(|t| t.is_finite()).unwrap_or(30.0).clamp(0.1, 120.0)).min(run.left());
        Ok(exec::Job { program, args, input: o.input, folder: o.folder, timeout })
    };
    let job = match prepare() {
        Ok(j) => j,
        Err(e) => return Ok(Err(e)),
    };
    let wake = run.wake.clone();
    let done = run.slowly(move || exec::run(&job, || wake.stopped()))?;
    Ok(done.map(|d| json!({ "ok": d.code == Some(0), "code": d.code, "out": d.out, "err": d.err })))
}
