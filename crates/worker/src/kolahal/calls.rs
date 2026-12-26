//! The functions that Kolahal's plugins call, made of the ones that every plugin of this launcher has. The launcher checks the permission
//! each time, as for any other plugin: nothing here is allowed more, and what is refused here is only refused earlier and in clearer words.
use super::cards::{Around, View, action, shown};
use super::log::Entry;
use super::marks::{self, plain};
use super::values::{cells, items, named, number, some, text};
use super::{Shown, State, clock, host};
use crate::base::{self, Values};
use serde_json::{Map, Value, json};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Times above this are milliseconds.
const LATE: f64 = 1e11;
const SEEN: usize = 500;
const STORED: usize = 1 << 20;
/// Values for one statement of the database.
const PLACES: usize = 32_766;
/// The longest `sleep`, in milliseconds.
const SLEEP: f64 = 5000.0;
/// Text in one item of a feed.
const SUMMARY: usize = 280;

type Answer = Result<Value, String>;

/// Kolahal asks the phone for these. A computer has no such thing, or this launcher keeps it to itself.
fn phone(name: &str) -> Option<&'static str> {
    let space = name.split('.').next().unwrap_or(name);
    Some(match (space, name) {
        ("usage", _) => "the launcher doesn't tell plugins how long you use your apps",
        (_, "device.unlocks" | "device.unlockLimit") => "a computer doesn't count how often it is unlocked",
        (_, "device.work" | "device.setWork") => "a computer has no work profile",
        (_, "device.dnd" | "device.setDnd") => "the launcher doesn't let plugins see or change Do Not Disturb",
        ("notifications", _) => "the launcher doesn't show plugins the notifications of other apps",
        ("apps", _) => "the launcher doesn't tell plugins which apps you have",
        ("termux", _) => "Termux is a terminal for phones",
        ("backup", _) => "the launcher doesn't give plugins the backup",
        ("wallpaper", _) => "the launcher doesn't let plugins change the wallpaper",
        _ => return None,
    })
}

/// What some of them give on a phone where they know nothing. Plugins handle that, so the rest of what they do still works, and a line under
/// it says what is missing.
fn nothing(name: &str, first: &Value) -> Option<Value> {
    Some(match name {
        "device.unlocks" if first.is_null() => 0.into(),
        // No days at all, and not days with 0: a plugin that looks for a quiet day would find one.
        "device.unlocks" | "notifications.recent" | "apps.list" => json!([]),
        "device.unlockLimit" | "device.work" => Value::Null,
        _ if name.starts_with("usage.") => Value::Null,
        _ => return None,
    })
}

impl State {
    fn uses(&self, what: &str) -> bool {
        self.header.uses.iter().any(|u| u == what)
    }
    /// In Kolahal a plugin stops when its header doesn't say what it uses, so its author sees it.
    fn needs(&self, name: &str, what: &str) -> Result<(), String> {
        let line = format!("{} @uses {what}", self.mark());
        if self.uses(what) { Ok(()) } else { Err(format!("{name} needs a `{line}` line\nAdd it at the top of the plugin")) }
    }
    /// How a line of the header begins.
    fn mark(&self) -> &'static str {
        if self.js { "//" } else { "--" }
    }

    pub fn call(&mut self, name: &str, args: &[Value]) -> Answer {
        let get = |i: usize| args.get(i).unwrap_or(&Value::Null);
        let said = |i: usize| some(get(i)).filter(|v| !v.is_object() && !v.is_array()).map(text);
        let must = |i: usize| said(i).ok_or_else(|| format!("{name}: argument {} must be text", i + 1));
        if let Some(why) = phone(name) {
            let nothing = nothing(name, get(0)).ok_or_else(|| format!("{name} doesn't work here: {why}"))?;
            self.run.lacks.entry(why).or_default().insert(name.into());
            return Ok(nothing);
        }
        match name {
            "log" | "md.log" => {
                let e = self.entry(args, name == "md.log");
                return Ok(self.log.add(e).into());
            }
            "line.set" => {
                let e = self.entry(args.get(2..).unwrap_or_default(), *get(1) == true);
                self.log.set(number(get(0)).unwrap_or(0.0) as usize, e)?;
            }
            "logs" => {
                let one = args.len() == 1 && (get(0).is_array() || get(0).is_object());
                for title in if one { items(get(0)) } else { args } {
                    self.log.add(Entry::new(text(title), ""));
                }
            }
            "status" => {
                let line: String = plain(&text(get(0))).lines().next().unwrap_or_default().chars().take(80).collect();
                let o = get(1);
                let share = number(&o["progress"]).map(|p| format!(" · {:.0}%", p.clamp(0.0, 1.0) * 100.0)).unwrap_or_default();
                let tone = some(&o["color"]).map(|c| marks::tone("status", &text(c))).transpose()?.filter(|_| *o != Value::Null);
                if line.is_empty() {
                    host("status", vec![])?;
                } else {
                    let how = json!({ "tone": tone.unwrap_or("normal"), "run": [self.header.id] });
                    host("status", vec![format!("{line}{share}").into(), how])?;
                }
            }
            "allowed" => {
                let what = must(0)?;
                let on = |list: &[String]| list.contains(&what);
                return Ok((what == "header"
                    || what == "widget" && self.run.widget
                    || on(&self.header.allowed)
                    || on(&self.header.events))
                .into());
            }
            "notify" => {
                if !self.header.notify {
                    return Ok(false.into());
                }
                host("notify", vec![plain(&text(get(0))).into(), plain(&text(get(1))).into()])?;
                return Ok(true.into());
            }
            "clipboard.set" => {
                self.needs(name, "clipboard")?;
                host("copy", vec![must(0)?.into()])?;
            }
            // As on a phone, where only the app in front may read it. Plugins handle that.
            "clipboard.get" => self.needs(name, "clipboard")?,
            "web.open" => {
                self.needs(name, "internet")?;
                let opened = host("open", vec![must(0)?.into()]);
                // As in Kolahal, the plugin only reads false. The user reads why.
                if let Err(why) = &opened {
                    self.run.unopened.get_or_insert_with(|| why.clone());
                }
                return Ok(opened.is_ok().into());
            }
            "launcher.run" => {
                self.needs(name, "commands")?;
                self.log.flush()?;
                host("run", vec![must(0)?.into()])?;
                return Ok(true.into());
            }
            "sleep" => {
                self.log.flush()?;
                rest(Duration::from_millis(number(get(0)).unwrap_or_default().clamp(0.0, SLEEP) as u64));
            }
            "module" => return host("source", vec![must(0)?.into()]),
            _ => return self.more(name, args),
        }
        Ok(Value::Null)
    }

    /// The functions with a dot.
    fn more(&mut self, name: &str, args: &[Value]) -> Answer {
        let get = |i: usize| args.get(i).unwrap_or(&Value::Null);
        let said = |i: usize| some(get(i)).filter(|v| !v.is_object() && !v.is_array()).map(text);
        let must = |i: usize| said(i).ok_or_else(|| format!("{name}: argument {} must be text", i + 1));
        match name.split_once('.').unwrap_or((name, "")) {
            ("page" | "widget" | "form" | "tty", _) => return self.show(name, args),
            ("fmt", style) => return format(style, args).map(Value::from),
            ("md", "escape") => return Ok(marks::escape(&text(get(0))).into()),
            ("os", "time") => {
                return if get(0).is_object() { clock::time(get(0)).map(Value::from) } else { Ok((clock::now() as i64).into()) };
            }
            ("os", "date") => {
                let at = if get(1).is_null() { clock::now() } else { number(get(1)).ok_or("os.date: the time must be a number")? };
                if at.fract() != 0.0 && !get(1).is_null() {
                    return Err("os.date: the time must be a whole number".into());
                }
                return clock::date(&said(0).unwrap_or_else(|| "%c".into()), at as i64);
            }
            ("store", "get") => return host("store.get", vec![must(0)?.into()]).map(|v| if v.is_null() { v } else { text(&v).into() }),
            ("store", "set") => {
                let value = some(get(1)).map(text);
                if value.as_ref().is_some_and(|v| v.len() > STORED) {
                    return Err("store.set: value too large\nA value can have 1 MB".into());
                }
                host("store.set", vec![must(0)?.into(), value.into()])?;
            }
            ("http", _) => {
                self.needs(name, "internet")?;
                self.log.flush()?;
                return self.web(name, args);
            }
            ("rss", "parse") => return feed(&must(0)?),
            ("rss", _) => {
                self.needs(name, "internet")?;
                self.log.flush()?;
                return self.rss(&must(0)?, name == "rss.fresh");
            }
            ("secrets", _) => {
                let name = must(0)?;
                if !self.header.secrets.contains(&name) {
                    return Err(format!(
                        "secrets.get needs a `{} @secret {} <website>` line\nAdd it at the top of the plugin",
                        self.mark(),
                        plain(&name)
                    ));
                }
                return host("secrets.get", vec![name.into()]);
            }
            ("db", "export") => return Err("db.export doesn't work here: this launcher has no files that last for one run".into()),
            ("db", what) => return self.base(what, args),
            ("schedule", what) => {
                self.needs(name, "schedule")?;
                return self.schedule(what, args);
            }
            ("files", what) => {
                self.needs(name, "files")?;
                return files(what, args);
            }
            ("todos" | "notes" | "reminders" | "calendar" | "feeds", _) => {
                let (space, what) = name.split_once('.').unwrap_or_default();
                self.needs(name, if what == "add" { "add" } else { space })?;
                return lists(space, what, args);
            }
            ("shader", "give") => return host("give", vec![text(get(0)).into(), get(1).clone()]),
            // Nice to have, so the plugin goes on without it.
            ("shader", "play" | "redraw") => {}
            // As on a phone that is too old for it: nothing, and the reason.
            ("shader", "picture") => return Ok(Value::Null),
            ("device", "battery") => {
                // No battery is one of which nobody knows the level, on a cable.
                let b = host(name, vec![])?;
                return Ok(if b.is_null() { json!({ "charging": true }) } else { b });
            }
            // Plugins ask so that they don't use up mobile data. Whether it is a cable or Wi-Fi, the launcher doesn't know.
            ("device", "network") => {
                let n = host(name, vec![])?;
                let kind = if n["metered"] == true { "cell" } else { "eth" };
                return Ok(if n["online"] == false { "offline" } else { kind }.into());
            }
            ("device", _) => return Err(format!("{name} doesn't work here: the launcher doesn't tell plugins about it")),
            _ => return Err(format!("there is no {name}")),
        }
        Ok(Value::Null)
    }

    /// `(title, body, ctx)` or `(title, ctx)`.
    fn entry(&mut self, args: &[Value], markdown: bool) -> Entry {
        let get = |i: usize| args.get(i).unwrap_or(&Value::Null);
        let (body, ctx) = if get(1).is_object() || get(1).is_array() { (&Value::Null, get(1)) } else { (get(1), get(2)) };
        let title = if get(0).is_null() { "nil".into() } else { text(get(0)) };
        let style = |t: String| if markdown { marks::markdown(&t) } else { t };
        let mut e = Entry::new(style(title), style(text(body)));
        e.even = [Value::from("1"), 1.into(), true.into()].contains(&ctx["mono"]);
        for a in items(&ctx["actions"]).iter().take(3).filter_map(action) {
            e.actions.push(a);
        }
        if self.header.allowed.iter().any(|a| a == "internet") {
            let mut links: Vec<(String, String)> = some(&ctx["url"]).map(|u| (String::new(), text(u))).into_iter().collect();
            links.extend([&e.title, &e.body].into_iter().flat_map(|t| marks::links(t)).take(4));
            links.extend(some(&ctx["image"]).map(|i| ("Open the picture".into(), text(i))));
            let web = |u: &String| u.starts_with("https://") || u.starts_with("http://");
            let links = links.into_iter().filter(|l| web(&l.1)).filter_map(|(label, url)| action(&json!({ "url": url, "label": label })));
            // Enter opens the link, as a tap does, and its buttons come after.
            e.actions.splice(0..0, links);
        }
        if self.header.allowed.iter().any(|a| a == "clipboard") {
            e.copy = some(&ctx["copy"]).map(|c| plain(&text(c)));
        }
        e
    }

    fn show(&mut self, name: &str, args: &[Value]) -> Answer {
        let what = args.first().unwrap_or(&Value::Null);
        match name {
            "page.show" | "page.log" => {
                if !what.is_object() {
                    return Err(format!("{name} expects a table\nSuch as {name}{{ title = \"Month\", cards = {{ … }} }}"));
                }
                // It is made now, so that a mistake is an error in this line.
                let mut view = View::default();
                view.page(what, &Around { now: clock::now() as i64, turned: &Default::default(), zone: &zone })?;
                if name == "page.log" {
                    return self.log.page(&view).map(|_| Value::Null);
                }
                self.run.offered = true;
                if self.run.page {
                    self.run.shown = Some(Shown::new(what.clone(), false));
                }
                Ok(self.run.page.into())
            }
            "widget.show" => {
                if !what.is_object() {
                    return Err("widget.show expects a table\nSuch as widget.show{ kind = \"stat\", value = 3 }".into());
                }
                if !self.run.widget {
                    return Ok(false.into());
                }
                let kind = self.header.widget.clone().unwrap_or_default();
                View::default().widget(what, &kind, "", &Around { now: clock::now() as i64, turned: &Default::default(), zone: &zone })?;
                self.run.shown = Some(Shown::new(what.clone(), true));
                Ok(true.into())
            }
            "widget.clear" => Ok(Value::Null),
            "form.error" => {
                let message = plain(&text(what));
                if self.run.values {
                    self.run.refused = Some((args.get(1).map(text).unwrap_or_default(), message));
                } else {
                    self.log.add(Entry { error: true, ..Entry::new(message, "") });
                }
                Ok(Value::Null)
            }
            "tty.screen" => {
                self.needs(name, "tty")?;
                if !self.run.page {
                    return Err("tty.screen opens only when you start the plugin".into());
                }
                self.screen = Some(super::screen::Screen::new(what, &self.header.title, clock::now()));
                Ok(Value::Null)
            }
            _ => {
                let screen = self.screen.as_mut().ok_or("there is no screen")?;
                screen.draw(name.strip_prefix("tty.").unwrap_or(name), args).map(|_| Value::Null)
            }
        }
    }

    fn web(&mut self, name: &str, args: &[Value]) -> Answer {
        let get = |i: usize| args.get(i).unwrap_or(&Value::Null);
        let mut ask = Map::new();
        let url = |v: &Value| some(v).map(text).ok_or_else(|| format!("{name} needs an address"));
        match name {
            "http.get" => {
                ask.insert("url".into(), url(get(0))?.into());
                ask.insert("headers".into(), get(1).clone());
            }
            "http.cached" => {
                ask.insert("url".into(), url(get(0))?.into());
                ask.insert("cache".into(), number(get(1)).unwrap_or(600.0).max(0.0).into());
            }
            "http.request" => {
                let o = get(0);
                for (field, value) in o.as_object().ok_or("http.request expects a table\nSuch as http.request{ url = … }")? {
                    match field.as_str() {
                        "url" | "method" | "body" | "headers" | "timeout" | "auth" => drop(ask.insert(field.clone(), value.clone())),
                        "contentType" => {}
                        "save" | "file" => {
                            return Err(format!(
                                "http.request: '{field}' doesn't work here: this launcher has no files that last for one run"
                            ));
                        }
                        other => return Err(format!("http.request: no field '{}'", plain(other))),
                    }
                }
                ask.insert("url".into(), url(&o["url"])?.into());
                let has = |h: &Value| h.as_object().is_some_and(|h| h.keys().any(|k| k.eq_ignore_ascii_case("content-type")));
                let kind = some(&o["contentType"]).map(text).or_else(|| o["body"].is_string().then(|| "text/plain; charset=utf-8".into()));
                if let Some(kind) = kind.filter(|_| !has(&o["headers"])) {
                    let mut headers = o["headers"].as_object().cloned().unwrap_or_default();
                    headers.insert("Content-Type".into(), kind.into());
                    ask.insert("headers".into(), headers.into());
                }
            }
            _ => return Err(format!("{name} doesn't work here: this launcher has no files that last for one run")),
        }
        // Every request of this launcher has the same one, which a plugin can't change.
        if let Some(headers) = ask.get_mut("headers").and_then(Value::as_object_mut) {
            headers.retain(|h, _| !h.eq_ignore_ascii_case("user-agent"));
        }
        ask.retain(|_, v| !v.is_null());
        let mut answer = host("http.request", vec![ask.into()])?;
        if name == "http.cached" {
            answer["cached"] = false.into();
        }
        Ok(answer)
    }

    fn rss(&mut self, url: &str, fresh: bool) -> Answer {
        let answer = host("http.request", vec![json!({ "url": url })])?;
        if answer["ok"] != true {
            return Err(format!("{url}: HTTP {}", answer["status"]));
        }
        let mut feed = feed(answer["body"].as_str().unwrap_or_default())?;
        if fresh {
            // The launcher's store takes keys of 200 bytes.
            let key = format!("rss.seen:{}", if url.len() < 180 { url.into() } else { format!("{:x}", hash(url)) });
            let mut seen: Vec<Value> = items(&host("store.get", vec![key.as_str().into()])?).to_vec();
            let id = |i: &Value| [&i["id"], &i["link"], &i["title"]].into_iter().map(text).find(|t| !t.is_empty()).unwrap_or_default();
            if let Some(items) = feed["items"].as_array_mut() {
                items.retain(|i| !seen.contains(&id(i).into()));
                seen.extend(items.iter().map(|i| Value::from(id(i))));
            }
            let most = seen.len().saturating_sub(SEEN);
            // Kept when the run is done, so that after an error the same ones come again.
            self.run.seen.push((key, seen.split_off(most).into()));
        }
        Ok(feed)
    }

    /// The plugin's own database, as for every plugin: see `base.rs`.
    fn base(&self, what: &str, args: &[Value]) -> Answer {
        let get = |i: usize| args.get(i).unwrap_or(&Value::Null);
        // Lua can't tell a list that ends with nil from a shorter one.
        let list = |v: &Value| match v {
            Value::Null => Ok(Values { list: vec![], open: !self.js }),
            Value::Array(_) | Value::Object(_) => Ok(Values { list: cells(v, PLACES), open: !self.js }),
            _ => Err(format!("db.{what}: the values must be a list")),
        };
        // The highest whole number that JavaScript can hold.
        let whole = if self.js { (1 << 53) - 1 } else { i64::MAX };
        let sql = get(0).as_str().unwrap_or_default();
        let lists = match what {
            "transaction" => return base::call(sql, "", &[], whole),
            "query" | "exec" => vec![list(get(1))?],
            "batch" => items(get(1)).iter().map(list).collect::<Result<_, _>>()?,
            "size" => vec![],
            _ => return Err(format!("there is no db.{what}")),
        };
        if sql.is_empty() && what != "size" {
            return Err(format!("db.{what}: argument 1 must be SQL"));
        }
        base::call(what, sql, &lists, whole).map_err(|e| format!("db.{what}: {e}"))
    }

    fn schedule(&self, what: &str, args: &[Value]) -> Answer {
        let get = |i: usize| args.get(i).unwrap_or(&Value::Null);
        match what {
            "at" => {
                let at = moment("schedule.at", get(0))?;
                let o = get(1);
                if let Some(other) = o.as_object().and_then(|o| o.keys().find(|k| *k != "id" && *k != "args")) {
                    return Err(format!("schedule.at: no option '{}'\nThere are: id, args", plain(other)));
                }
                let id = some(&o["id"]).map_or_else(|| "run".into(), text);
                host("schedule.at", vec![at.into(), json!({ "name": id, "data": { "args": o["args"] } })])?;
                Ok(Value::Null)
            }
            "list" => {
                let all = host("schedule.list", vec![])?;
                let one = |r: &Value| json!({ "id": r["name"], "at": r["at"], "args": r["data"]["args"] });
                Ok(items(&all).iter().map(one).collect())
            }
            "cancel" if !args.is_empty() => {
                let id = some(get(0)).map(text).ok_or("schedule.cancel: the id is nil")?;
                host("schedule.cancel", vec![id.into()])
            }
            "cancel" => {
                let mut any = false;
                for r in items(&host("schedule.list", vec![])?) {
                    any |= host("schedule.cancel", vec![r["name"].clone()])? == true;
                }
                Ok(any.into())
            }
            _ => Err(format!("there is no schedule.{what}")),
        }
    }
}

/// Waiting without work. The sandbox has no `nanosleep`, but this waits on a futex, which it has. `park_timeout` would do that too, but first it asks
/// for the number of the thread, which the sandbox answers by ending the worker.
fn rest(time: Duration) {
    let (end, nobody, bell) = (Instant::now() + time, Mutex::new(()), Condvar::new());
    let mut held = nobody.lock().unwrap_or_else(PoisonError::into_inner);
    while let Some(left) = end.checked_duration_since(Instant::now()).filter(|l| !l.is_zero()) {
        held = bell.wait_timeout(held, left).unwrap_or_else(PoisonError::into_inner).0;
    }
}

pub fn zone(zone: &str) -> Answer {
    host("time.parts", vec![(clock::now() as i64).into(), zone.into()])
}

/// The same with every version of Rust, unlike `DefaultHasher`: what is stored under it must be found again.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

fn feed(xml: &str) -> Answer {
    let f = crate::feed::parse(xml).map_err(|e| format!("This isn't a feed: {e}"))?;
    let one = |i: &Value| {
        let date = text(&i["date"]);
        let time = host("time.parse", vec![date.as_str().into()]).ok().and_then(|t| number(&t)).map(|t| t as i64);
        let all: String = text(&i["text"]).split_whitespace().collect::<Vec<_>>().join(" ");
        let mut summary: String = all.chars().take(SUMMARY).collect();
        if summary.len() < all.len() {
            summary.push('…');
        }
        let title = Some(text(&i["title"])).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| all.chars().take(80).collect());
        let some_text = |t: String| if t.is_empty() { Value::Null } else { t.into() };
        json!({
            "title": title, "link": some_text(text(&i["link"])), "id": i["id"], "date": some_text(date), "time": time,
            "summary": some_text(summary), "author": i["author"], "image": i["image"], "comments": i["comments"], "duration": i["duration"],
        })
    };
    let items: Vec<Value> = items(&f["items"]).iter().take(300).map(one).collect();
    Ok(json!({ "title": f["title"], "link": f["link"], "icon": null, "items": items }))
}

/// Only names in the folder that the user gave, as in Kolahal. The launcher checks the path again.
fn files(what: &str, args: &[Value]) -> Answer {
    let folder = host("files.folders", vec![])?;
    let folder =
        items(&folder).first().map(text).ok_or("This plugin has no folder yet\nGive it one with “plugin allow … files <folder>”")?;
    let name = |i: usize| {
        let name = args.get(i).map(text).unwrap_or_default();
        let fine = (1..=120).contains(&name.chars().count())
            && !name.starts_with('.')
            && !name.contains(['/', '\\'])
            && !name.chars().any(char::is_control);
        if fine {
            Ok(format!("{}/{name}", folder.trim_end_matches('/')))
        } else {
            Err(format!("files.{what}: this isn't the name of a file"))
        }
    };
    match what {
        "list" => {
            let all = host("files.list", vec![folder.clone().into()])?;
            let one = |f: &Value| json!({ "name": f["name"], "size": f["size"], "changed": f["changed"] });
            Ok(items(&all).iter().filter(|f| f["folder"] != true).map(one).collect())
        }
        "read" => host("files.read", vec![name(0)?.into()]),
        "write" => host("files.write", vec![name(0)?.into(), args.get(1).map(text).unwrap_or_default().into()]).map(|_| Value::Null),
        "delete" => Err("files.delete doesn't work here: the launcher lets plugins write files, not delete them".into()),
        _ => Err(format!("files.{what} doesn't work here: this launcher has no files that last for one run")),
    }
}

/// Kolahal's entries have numbers, and plugins count on it: `math.floor(t.id)`. Those of our own lists end with one, `todo/000000000012`.
fn number_of(id: &Value) -> Value {
    let id = text(id);
    let end = id.rsplit('/').next().unwrap_or_default();
    // Others are only told apart by it. 48 bits fit into a number of JavaScript.
    end.parse::<u64>().ok().filter(|n| *n < 1 << 48).unwrap_or_else(|| hash(&id) >> 16).into()
}

/// The user's own lists, as this launcher keeps them.
fn lists(space: &str, what: &str, args: &[Value]) -> Answer {
    let get = |i: usize| args.get(i).unwrap_or(&Value::Null);
    let most = |usual: f64, most: f64| Value::from(number(get(0)).unwrap_or(usual).clamp(1.0, most) as i64);
    let all = |name: &str, args: Vec<Value>, one: &dyn Fn(&Value) -> Value| -> Result<Vec<Value>, String> {
        Ok(items(&host(name, args)?).iter().map(one).collect())
    };
    match (space, what) {
        ("todos", "list") => {
            let day = |t: &Value| t["due"].as_str().and_then(clock::parse_day);
            let one = |t: &Value| {
                let at = t["at"]
                    .as_str()
                    .and_then(|a| a.split_once(':'))
                    .and_then(|(h, m)| Some(h.parse::<i64>().ok()? * 3600 + m.parse::<i64>().ok()? * 60));
                json!({
                    "id": number_of(&t["id"]), "text": t["text"], "done": !t["done"].is_null() && t["done"] != false, "pinned": t["pin"] == true,
                    "tags": t["tags"], "description": null, "when": t["done"],
                    "due": day(t).map(|d| d + at.unwrap_or(0)), "allDay": day(t).map(|_| at.is_none()),
                })
            };
            let mut all = all("lists.todos", vec![], &one)?;
            // The open ones first, by day, and of the done ones the last first.
            let place = |t: &Value| {
                let (done, last) = (t["done"] == true, -t["when"].as_i64().unwrap_or(0));
                if done { (true, false, last) } else { (false, t["pinned"] != true, t["due"].as_i64().unwrap_or(i64::MAX)) }
            };
            all.sort_by_key(place);
            all.truncate(200);
            all.iter_mut().filter_map(Value::as_object_mut).for_each(|t| drop(t.remove("when")));
            Ok(all.into())
        }
        ("todos", "setDone") => {
            let id = number(get(0))
                .filter(|n| n.fract() == 0.0 && (0.0..1e12).contains(n))
                .ok_or("todos.setDone: argument 1 must be the id of a todo")?;
            let done = get(1).as_bool().ok_or("todos.setDone: argument 2 must be true or false")?;
            host("lists.done", vec![format!("todo/{:012}", id as u64).into(), done.into()])
        }
        ("notes", "list") => {
            let one =
                |n: &Value| json!({ "id": number_of(&n["id"]), "text": n["text"], "created": n["changed"], "pinned": n["pin"] == true });
            let mut all = all("lists.notes", vec![most(10.0, 50.0)], &one)?;
            all.sort_by_key(|n| n["pinned"] != true);
            Ok(all.into())
        }
        ("reminders", "list") => {
            let one = |r: &Value| json!({ "id": number_of(&r["id"]), "text": r["text"], "at": r["at"], "repeats": r["repeats"] });
            let mut all = all("lists.reminders", vec![], &one)?;
            all.sort_by_key(|r| r["at"].as_f64().map_or(i64::MAX, |at| at as i64));
            all.truncate(200);
            Ok(all.into())
        }
        ("calendar", "events") => {
            let days = most(3.0, 30.0);
            let today = clock::midnight(clock::now() as i64);
            // One is only today, not the next 24 hours.
            let end = clock::midnight(today + days.as_i64().unwrap_or(1) * 86400 + 43200);
            let one = |e: &Value| {
                let whole = |v: &Value| v.as_f64().map(|t| t as i64);
                let from = whole(&e["from"]).unwrap_or(0);
                json!({
                    "id": number_of(&e["id"]), "title": e["title"], "starts": if e["whole_day"] == true { from.max(today) } else { from },
                    "ends": whole(&e["to"]).unwrap_or(from), "allDay": e["whole_day"] == true, "where": e["note"], "calendar": e["source"],
                })
            };
            let mut all = all("lists.events", vec![days.clone()], &one)?;
            let starts = |e: &Value| e["starts"].as_i64().unwrap_or(0);
            all.retain(|e| starts(e) < end);
            all.sort_by_key(|e| (clock::midnight(starts(e)), e["allDay"] != true, starts(e)));
            all.truncate(100);
            Ok(all.into())
        }
        ("feeds", "unread") => {
            let one = |a: &Value| {
                let summary: String = text(&a["text"]).chars().take(SUMMARY).collect();
                let date = number(&a["date"]).map(|d| clock::iso(d as i64));
                json!({
                    "id": a["id"], "feed": a["feed"], "title": a["title"], "link": a["link"], "time": a["date"], "date": date,
                    "summary": Some(summary).filter(|s| !s.is_empty()),
                })
            };
            Ok(all("lists.unread", vec![most(10.0, 50.0)], &one)?.into())
        }
        (_, "add") => {
            let mut said = text(get(0));
            let more = if space == "reminders" { get(2) } else { get(1) };
            // Our todos have one line, and a note's title is its first one.
            if let Some(description) = some(&more["description"]).filter(|_| space == "todos") {
                said = format!("{said} – {}", text(description).lines().collect::<Vec<_>>().join(" "));
            }
            if let Some(title) = some(&more["title"]).filter(|_| space == "notes") {
                said = format!("{}\n{said}", text(title));
            }
            let mut item = json!({ "text": said });
            if space == "reminders" {
                item["at"] = moment("reminders.add", get(1))?.into();
            }
            for (theirs, ours) in [("tags", "tags"), ("pinned", "pin"), ("repeats", "repeats")] {
                if let Some(v) = some(&more[theirs]) {
                    item[ours] = v.clone();
                }
            }
            if let Some(due) = number(&more["due"]).map(|n| n as i64) {
                item["due"] = clock::iso(due).into();
                if more["allDay"] != true {
                    item["at"] = clock::clock(due).into();
                }
            }
            Ok(number_of(&host("lists.add", vec![space.trim_end_matches('s').into(), item])?))
        }
        _ => Err(format!("there is no {space}.{what}")),
    }
}

/// A time in seconds.
fn moment(call: &str, v: &Value) -> Result<i64, String> {
    let n = v.as_f64().ok_or_else(|| format!("{call} expects a time in seconds, as os.time() gives it"))?;
    if n.abs() > LATE { Err(format!("{call}: this looks like milliseconds\nDivide it by 1000")) } else { Ok(n.floor() as i64) }
}

/// `fmt.…`
fn format(what: &str, args: &[Value]) -> Result<String, String> {
    let get = |i: usize| args.get(i).unwrap_or(&Value::Null);
    let shown_text = |v: &Value| if v.is_null() { "nil".into() } else { text(v) };
    let call = format!("fmt.{what}");
    let now = clock::now() as i64;
    if let Some(styled) = marks::style(what, &shown_text(get(0))).filter(|_| what != "tag") {
        return Ok(styled);
    }
    let rows = |v: &Value| -> Result<Vec<Value>, String> {
        v.as_array()
            .cloned()
            .or_else(|| v.as_object().filter(|o| o.is_empty()).map(|_| vec![]))
            .ok_or_else(|| format!("{call} expects a list"))
    };
    let options = |known: &[&str]| -> Result<&Value, String> {
        let o = get(1);
        let odd = o.as_object().and_then(|o| o.keys().find(|k| !known.contains(&k.as_str())));
        match odd {
            Some(k) => Err(format!("{call}: no option '{}'\nThere are: {}", plain(k), known.join(", "))),
            None => Ok(o),
        }
    };
    let number_of = |v: &Value, what: &str| v.as_f64().filter(|n| n.is_finite()).ok_or_else(|| format!("{call}: {what} must be a number"));
    let with = |n: f64, unit: &str| format!("{}{unit}", shown(n));
    Ok(match what {
        "color" => marks::color(&call, &text(get(0)), &shown_text(get(1)))?,
        "tag" if args.len() < 2 => marks::tag("accent", &shown_text(get(0)))?,
        "tag" => marks::tag(&text(get(0)), &shown_text(get(1)))?,
        "link" => marks::link(&shown_text(get(0)), &text(get(1))),
        "list" => marks::list(&rows(get(0))?.iter().map(shown_text).collect::<Vec<_>>(), *get(1) == true),
        "table" => {
            let all = rows(get(0)).map_err(|_| "fmt.table expects a list of rows, each a list of cells")?;
            let table: Vec<Vec<String>> = all.iter().map(|r| cells(r, 8).iter().map(text).collect()).collect();
            marks::table(&table, get(1)["header"] == true)
        }
        "plain" => plain(&text(get(0))),
        "bar" => {
            let o = options(&["max", "color"])?;
            let max = number(&o["max"]).unwrap_or(1.0);
            marks::meter(0.0, number_of(get(0), "the value")? / max, &color(&call, o)?, "", "")
        }
        "bars" => {
            let o = options(&["max", "unit", "color"])?;
            let (all, color, unit) = (rows(get(0))?, color(&call, o)?, text(&o["unit"]));
            let mut bars = vec![];
            for r in &all {
                bars.push((
                    text(named(r, 0, "label")),
                    number_of(named(r, 1, "value"), "each value")?,
                    some(named(r, 2, "text")).map(text),
                ));
            }
            let max = number(&o["max"]).unwrap_or_else(|| bars.iter().map(|b| b.1).fold(0.0, f64::max));
            let share = |n: f64| if max > 0.0 { n / max } else { 0.0 };
            let line = |b: &(String, f64, Option<String>)| {
                marks::meter(0.0, share(b.1), &color, &b.0, &b.2.clone().unwrap_or_else(|| with(b.1, &unit)))
            };
            marks::more(bars.iter().map(line).collect(), all.len())
        }
        "ranges" => {
            let o = options(&["min", "max", "unit", "color"])?;
            let (all, color, unit) = (rows(get(0))?, color(&call, o)?, text(&o["unit"]));
            let mut bars = vec![];
            for r in &all {
                let (low, high) = (number_of(named(r, 1, "low"), "each low")?, number_of(named(r, 2, "high"), "each high")?);
                let said = |i: usize, name: &str, n: f64| some(named(r, i, name)).map_or_else(|| with(n, &unit), text);
                bars.push((text(named(r, 0, "label")), low, high, said(3, "lowText", low), said(4, "highText", high)));
            }
            let min = number(&o["min"]).unwrap_or_else(|| bars.iter().map(|b| b.1).fold(f64::INFINITY, f64::min));
            let max = number(&o["max"]).unwrap_or_else(|| bars.iter().map(|b| b.2).fold(f64::NEG_INFINITY, f64::max));
            let share = |n: f64| if max > min { (n - min) / (max - min) } else { 0.0 };
            // The lows stand in a column too.
            let wide = bars.iter().map(|b| plain(&b.0).chars().count()).max().unwrap_or(0);
            let low = bars.iter().map(|b| plain(&b.3).chars().count()).max().unwrap_or(0);
            let line = |b: &(String, f64, f64, String, String)| {
                let label = format!(
                    "{}{}  {}{}",
                    b.0,
                    " ".repeat(wide - plain(&b.0).chars().count()),
                    " ".repeat(low - plain(&b.3).chars().count()),
                    b.3
                );
                marks::meter(share(b.1), share(b.2), &color, &label, &b.4)
            };
            marks::more(bars.iter().map(line).collect(), all.len())
        }
        "stats" => {
            let all = rows(get(0))?;
            marks::stats(&all.iter().map(|i| (text(named(i, 0, "value")), text(named(i, 1, "label")))).collect::<Vec<_>>())
        }
        "clock" => clock::clock(moment(&call, get(0))?),
        "day" => clock::day_name(moment(&call, get(0))?, now),
        "ago" => clock::ago(moment(&call, get(0))?, now),
        "duration" => clock::duration(moment(&call, get(0))?),
        _ => return Err(format!("there is no {call}")),
    })
}
fn color(call: &str, o: &Value) -> Result<String, String> {
    let name = some(&o["color"]).map_or_else(|| "accent".into(), text);
    marks::tone(call, &name).map(|_| name)
}
