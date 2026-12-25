//! Keys for services on the web, `[[secret]]` in plugin.toml. Only the user types one, on a page of the launcher, and it is kept in the keyring.
//! The plugin gets a text that stands for it. The launcher puts the key in its place when a request goes to the one host that the user agreed to,
//! and takes it out of the answer again. That helps against an accident, and against a plugin that is tricked. It doesn't help against a host
//! that gives the key away on purpose.
use crate::api::allowed;
use crate::db::Choice;
use crate::host::{Handler, Host, Plugin};
use crate::manifest::{Key, is_host_rule};
use crate::run::{Run, Stop};
use crate::values::Args;
use crate::{manage, page, time};
use launcher_core::entry::clean;
use launcher_core::page::{Body, Button, Card, Field, Input, Page};
use launcher_core::{Activation, Event, Line, Output, PageEvent, Secret, Source, Tone};
use launcher_http as http;
use serde_json::Value;
use std::collections::BTreeMap;
use std::hash::{BuildHasher, Hasher};
use std::sync::Arc;
use url::Url;
use url::form_urlencoded::byte_serialize;

/// Letters of a key. A shorter one would be found in answers where it only happens to stand.
const LETTERS: std::ops::RangeInclusive<usize> = 4..=4000;

/// Whose secrets these are in the keyring. An id is one word, and nobody but a plugin has an owner with a colon.
fn owner(plugin: &str) -> String {
    format!("plugin:{plugin}")
}

/// The site that gets this key. None: the user hasn't typed one, or typed it for another host.
fn site<'a>(key: &Key, choice: &'a Choice) -> Option<&'a str> {
    choice.keys.get(&key.name).map(String::as_str).filter(|site| key.host == "*" || key.host == *site)
}
fn wanted(plugin: &Plugin) -> &[Key] {
    plugin.manifest.as_ref().map(|m| m.permissions.secrets.as_slice()).unwrap_or_default()
}
/// Those that aren't there yet.
pub fn missing(plugin: &Plugin) -> Vec<&Key> {
    let choice = plugin.choice();
    wanted(plugin).iter().filter(|k| site(k, &choice).is_none()).collect()
}

/// Something with the keyring, while the user looks at the launcher. If the keyring asks them, the window steps aside for so long. The number is the
/// press for what comes after it.
fn unlocked<T>(host: &Host, id: &str, press: u64, work: impl FnOnce() -> Result<T, String>) -> (Result<T, String>, u64) {
    let Some(engine) = host.engine().upgrade() else { return (Err("the launcher is ending".into()), press) };
    let (result, press) = engine.with_keyring(&*host.secrets, &owner(id), press, work);
    if press.is_none() {
        let text = format!("Nothing was done with the keys of “{}”", clean(id));
        host.send(Event::Notify { title: "Your keyring stayed locked".into(), text, buttons: vec![] });
    }
    (result, press.unwrap_or(0))
}
/// The same for all that ends in `clear`. Some keyrings ask before they delete something, also when they are open.
fn removed<T>(host: &Host, id: &str, press: u64, work: impl FnOnce() -> Result<T, String>) -> (Result<T, String>, u64) {
    let Some(engine) = host.engine().upgrade() else { return (Err("the launcher is ending".into()), press) };
    let (result, press) = engine.out_of_keyring(&*host.secrets, &owner(id), press, work);
    if press.is_none() {
        let text = format!("The keys of “{}” are still in your keyring", clean(id));
        host.send(Event::Notify { title: "No key was removed".into(), text, buttons: vec![] });
    }
    (result, press.unwrap_or(0))
}

// ---------- for a run ----------

/// A key that a run has asked for.
pub struct Held {
    name: String,
    site: String,
    /// What the plugin has instead. Another one in each run, so that nobody can write it into a text that the plugin only passes on.
    stand: String,
    /// Only as long as one event takes.
    key: Option<Secret>,
}

impl Held {
    pub fn lose(&mut self) {
        self.key = None;
    }
    /// What stands for it in an answer that is kept for later runs.
    fn neutral(&self) -> String {
        stand(&self.name, 0)
    }
}

fn stand(name: &str, number: u64) -> String {
    format!("key-{name}-{number:016x}")
}

/// `secrets.get(name)`. It doesn't touch the keyring.
pub fn call(run: &mut Run, a: &Args) -> Result<Value, String> {
    let name = a.text(0, "name")?;
    let plugin = run.plugin.clone();
    let Some(key) = wanted(&plugin).iter().find(|k| k.name == name) else {
        return Err(format!("secrets.get: plugin.toml has no [[secret]] with the name “{}”", clean(&name)));
    };
    allowed(run, "secrets")?;
    let choice = plugin.choice();
    let Some(site) = site(key, &choice) else { return Ok(Value::Null) };
    if let Some(k) = run.keys.iter().find(|k| k.name == name && k.site == site) {
        return Ok(k.stand.as_str().into());
    }
    // The numbers behind the hash maps of the standard library come from the system, and are others each time.
    let stand = stand(&name, std::hash::RandomState::new().build_hasher().finish());
    run.keys.push(Held { name, site: site.into(), stand: stand.clone(), key: None });
    Ok(stand.into())
}

/// The keys in one request: each form in which one can come back, and what the plugin gets in its place. The longest first.
#[derive(Default)]
pub struct Used(Vec<(Secret, String)>);

impl Used {
    fn add(&mut self, form: String, stand: &str) {
        if form.len() >= *LETTERS.start() && !self.0.iter().any(|(f, _)| f.reveal() == form) {
            self.0.push((Secret::new(form), stand.into()));
        }
    }
    fn add_key(&mut self, key: &str, stand: &str) {
        let json = |text: &str| text[1..text.len() - 1].to_string();
        let quoted = json(&Value::from(key).to_string());
        let ascii: String =
            quoted.encode_utf16().map(|c| if c < 128 { char::from(c as u8).to_string() } else { format!("\\u{c:04x}") }).collect();
        let form: String = byte_serialize(key.as_bytes()).collect();
        let html = key.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        for form in [
            key.into(),
            quoted.replace('/', "\\/"),
            ascii.replace('/', "\\/"),
            quoted,
            ascii,
            form.replace('+', "%20"),
            form.replace('+', "%20").replace("%7E", "~"),
            lower(&form),
            lower(&form.replace('+', "%20")),
            form,
            html.replace('"', "&quot;"),
            html,
            base64(key.as_bytes(), false),
            base64(key.as_bytes(), true),
        ] {
            self.add(form, stand);
        }
        self.0.sort_by_key(|(f, _)| std::cmp::Reverse(f.reveal().len()));
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// The text without the keys.
    pub fn hide(&self, mut text: String) -> String {
        for (form, stand) in &self.0 {
            // A short key a million times must not become a long text a million times.
            let stand = if text.matches(form.reveal()).nth(1000).is_some() { "…" } else { stand };
            if text.contains(form.reveal()) {
                text = text.replace(form.reveal(), stand);
            }
        }
        text
    }
}

/// "%2F" as "%2f", the other way to write it.
fn lower(form: &str) -> String {
    let mut after = 3; // Signs since the last %.
    let one = |c: char| {
        after = if c == '%' { 0 } else { after + 1 };
        if after <= 2 { c.to_ascii_lowercase() } else { c }
    };
    form.chars().map(one).collect()
}

fn base64(data: &[u8], web: bool) -> String {
    let mut signs = *b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    if web {
        (signs[62], signs[63]) = (b'-', b'_');
    }
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for part in data.chunks(3) {
        let n = part.iter().fold(0u32, |n, b| n << 8 | *b as u32) << (8 * (3 - part.len()));
        for i in 0..4 {
            match i <= part.len() {
                true => out.push(signs[(n >> (18 - 6 * i) & 63) as usize] as char),
                false if !web => out.push('='),
                false => {}
            }
        }
    }
    out
}

/// The same request in every run, for the answers that are kept.
pub fn neutral(run: &Run, mut text: String) -> String {
    run.keys.iter().for_each(|k| text = text.replace(&k.stand, &k.neutral()));
    text
}
/// Does it hold something that looks as if we had written it? Then it would become the plugin's own later.
pub fn doubtful(run: &Run, text: &str) -> bool {
    run.keys.iter().any(|k| text.contains(&k.neutral()))
}
/// An answer that was kept, for this run.
pub fn again(run: &Run, mut text: String) -> String {
    run.keys.iter().for_each(|k| text = text.replace(&k.neutral(), &k.stand));
    text
}

/// Put the keys into a request, in the last moment. `auth`: a name and a password for the site, both can be a key. What comes back is needed for
/// the answer. A request with a key in it goes to the site of that key and nowhere else, also after a redirect: `rules` changes.
pub fn fill(
    run: &mut Run,
    r: &mut http::Request,
    auth: Option<(String, String)>,
    rules: &mut Vec<String>,
) -> Result<Result<Used, String>, Stop> {
    let mut used = Used::default();
    let basic = |user: &str, password: &str| base64(format!("{user}:{password}").as_bytes(), false);
    let mine: Vec<usize> = (0..run.keys.len())
        .filter(|i| {
            let stand = run.keys[*i].stand.as_str();
            let has = |text: &str| text.contains(stand);
            has(&r.url)
                || r.headers.iter().any(|(n, v)| has(n) || has(v))
                || r.body.as_ref().is_some_and(|b| b.windows(stand.len()).any(|w| w == stand.as_bytes()))
                || auth.as_ref().is_some_and(|(u, p)| has(u) || has(p))
        })
        .collect();
    let (mut user, mut password) = auth.clone().unwrap_or_default();
    for i in mine {
        let Held { name, site, stand, .. } = &run.keys[i];
        let (name, site, stand) = (name.clone(), site.clone(), stand.clone());
        // It must still be the user's wish, and that very site.
        let choice = run.plugin.choice();
        let still = wanted(&run.plugin).iter().any(|k| k.name == name && self::site(k, &choice) == Some(&site));
        if !still {
            return Ok(Err(format!("not allowed: the key “{name}” was taken away or is for another website now")));
        }
        if let Err(e) = run.host.permitted(&run.plugin, "secrets") {
            return Ok(Err(e)); // As it is saved: perhaps they took it away in another session.
        }
        let mut url = match Url::parse(&r.url) {
            Ok(url) => url,
            Err(e) => return Ok(Err(format!("this isn't an address: {e}"))),
        };
        if url.host_str() != Some(site.as_str()) {
            return Ok(Err(format!("not allowed: the key “{name}” is only for {site}")));
        }
        let query = url.query().unwrap_or_default().to_string();
        url.set_query(None);
        url.set_fragment(None);
        let elsewhere = url.as_str().contains(&stand)
            || r.headers.iter().any(|(n, _)| n.contains(&stand))
            || r.body.as_ref().is_some_and(|b| b.windows(stand.len()).any(|w| w == stand.as_bytes()));
        if elsewhere {
            return Ok(Err(format!(
                "not allowed: the key “{name}” can be in the value of a header, in query, or in auth, and nowhere else"
            )));
        }
        // With a part of an answer the key could come back in parts, which nobody recognizes.
        if r.headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("range")) {
            return Ok(Err(format!("not allowed: a request with the key “{name}” can't ask for a part of the answer")));
        }
        if let Err(e) = read(run, i)? {
            return Ok(Err(e));
        }
        let key = run.keys[i].key.as_ref().expect("just read").clone();
        let key = key.reveal();
        let shown = |c: char| c == ' ' || c.is_ascii_graphic();
        if !key.chars().all(shown) && r.headers.iter().any(|(_, v)| v.contains(&stand)) {
            return Ok(Err(format!("the key “{name}” has letters that a header can't have. With auth and query it works")));
        }
        used.add_key(key, &stand);
        if !query.is_empty() {
            url.set_query(Some(&query.replace(&stand, &byte_serialize(key.as_bytes()).collect::<String>())));
        }
        r.url = url.into();
        for (_, value) in &mut r.headers {
            *value = value.replace(&stand, key);
        }
        (user, password) = (user.replace(&stand, key), password.replace(&stand, key));
        *rules = vec![site];
    }
    if let Some((u, p)) = auth {
        let sent = basic(&user, &password);
        if !used.is_empty() {
            used.add(sent.clone(), &basic(&u, &p));
            used.0.sort_by_key(|(f, _)| std::cmp::Reverse(f.reveal().len()));
        }
        r.headers.retain(|(n, _)| !n.eq_ignore_ascii_case("authorization"));
        r.headers.push(("Authorization".into(), format!("Basic {sent}")));
    }
    Ok(Ok(used))
}

/// Get it from the keyring.
fn read(run: &mut Run, i: usize) -> Result<Result<(), String>, Stop> {
    let k = &run.keys[i];
    if k.key.is_some() {
        return Ok(Ok(()));
    }
    let (host, id, user, press) = (run.host.clone(), run.plugin.id.clone(), run.user.is_some(), run.activation.press);
    let (name, entry) = (k.name.clone(), entry(&k.name, &k.site));
    let (got, press) = run.slowly(move || {
        let (keyring, owner) = (&host.secrets, owner(&id));
        // A question that comes out of nowhere would be a good way to learn the password of the keyring.
        match keyring.locked(&owner) {
            Ok(true) if !user => (Err("the keyring is locked, and nobody is asked for it by a plugin that runs by itself".into()), press),
            Err(e) if !user => (Err(e), press), // It may ask.
            _ => unlocked(&host, &id, press, || keyring.get(&owner, &entry)),
        }
    })?;
    run.activation.press = press;
    match got {
        Ok(Some(key)) => {
            run.keys[i].key = Some(key);
            Ok(Ok(()))
        }
        Ok(None) => Ok(Err(format!("the key “{name}” isn't in the keyring any more. Type “plugin secret {}”", run.plugin.id))),
        Err(e) => {
            run.used.offline = true; // It isn't the plugin's fault, and a timer tries again.
            Ok(Err(format!("the key “{name}”: {e}")))
        }
    }
}

// ---------- for the user ----------

const FORM: &str = "keys";
/// Before the name of a key, in the ids of the fields for its site and of its button.
const SITE: &str = "site ";
const REMOVE: &str = "remove ";

/// Its name in the keyring. The site is in there too, so that no key for one site is ever read for another one, whatever else goes wrong.
fn entry(name: &str, site: &str) -> String {
    format!("{name}@{site}")
}

/// `plugin secret weather`: a page where the user types the keys. `plugin secret weather api-key remove`.
pub fn command(host: &Arc<Host>, p: &Arc<Plugin>, args: &[&str], press: u64, out: &Output) -> Result<(), String> {
    p.ready()?;
    let names = || wanted(p).iter().map(|k| k.name.as_str()).collect::<Vec<_>>().join(", ");
    if wanted(p).is_empty() {
        return Err(format!("{} needs no keys", p.name()));
    }
    if args.first().is_some_and(|n| !wanted(p).iter().any(|k| k.name == **n)) {
        return Err(format!("the name of a key is one of: {}. The key itself is typed on a page: “plugin secret {}”", names(), p.id));
    }
    match args {
        [] | [_] => {
            show(host, p, press, None);
            Ok(())
        }
        [name, "remove"] => {
            removed(host, &p.id, press, || remove(host, p, name)).0?;
            out.text(&format!("The key “{name}” is gone"));
            Ok(())
        }
        _ => Err(format!("type “plugin secret {0}” to set a key, or “plugin secret {0} <name> remove”", p.id)),
    }
}

/// The user typed the key itself into the prompt, or something else that isn't a name. Such a line never reaches the disk.
pub fn typed(host: &Host, line: &str) -> bool {
    let words: Vec<&str> = line.split_whitespace().collect();
    let ["plugin", "secret", id, more @ ..] = words.as_slice() else { return false };
    let name = |n: &str| host.plugin(id).is_some_and(|p| wanted(&p).iter().any(|k| k.name == n));
    !matches!(more, [] | [_] | [_, "remove"]) || more.first().is_some_and(|n| !name(n))
}

fn show(host: &Arc<Host>, p: &Arc<Plugin>, press: u64, problem: Option<String>) {
    let shown = (p.stamp.clone(), wanted(p).to_vec());
    let id = p.id.clone();
    let handler: Handler = Arc::new(move |host, page, event, activation| {
        if event == PageEvent::Closed {
            return;
        }
        let (host, id, shown, activation) = (host.clone(), id.clone(), shown.clone(), activation.clone());
        // The keyring may ask the user something, and other pages have to go on.
        std::thread::spawn(move || answer(&host, &id, &shown, page, event, &activation));
    });
    draw(host, p, host.own_page(handler), press, problem);
}

fn draw(host: &Host, p: &Plugin, id: u64, press: u64, problem: Option<String>) {
    let (choice, mut fields, mut buttons) = (p.choice(), vec![], vec![]);
    for k in wanted(p) {
        let site = site(k, &choice);
        if k.host == "*" {
            let input = Input::Text { value: site.unwrap_or_default().into(), hint: "example.org".into(), lines: 1 };
            let help = "The only website that gets this key".into();
            fields.push(Field { id: format!("{SITE}{}", k.name), label: "Website".into(), help, warn: String::new(), input });
        }
        let to = site.unwrap_or(if k.host == "*" { "this website" } else { &k.host });
        let input = Input::Secret { set: site.is_some() };
        fields.push(Field {
            id: k.name.clone(),
            label: k.name.clone(),
            help: format!("{}. Goes only to {to}", k.about),
            warn: String::new(),
            input,
        });
        if site.is_some() {
            buttons.push(Button { id: format!("{REMOVE}{}", k.name), label: format!("Remove {}", k.name), tone: Tone::Error });
        }
    }
    let about =
        "The keys stay in your keyring. The plugin never sees them: the launcher puts them into its requests to the websites named here.";
    let text = problem.iter().map(|t| Line::toned(t, Tone::Error)).chain([Line::plain(about)]).collect();
    let card = |id: &str, body| Card { id: id.into(), title: String::new(), column: 0, body };
    if let Some(engine) = host.engine().upgrade() {
        let page = Page {
            id,
            press,
            by: "Keys in your keyring".into(),
            title: format!("Keys for {}", p.name()),
            columns: 1,
            cards: vec![card("about", Body::Text(text)), card(FORM, Body::Form { fields, submit: "Save".into() })],
            buttons,
            ..Page::default()
        };
        engine.page(crate::ID, page);
    }
}

fn answer(host: &Arc<Host>, id: &str, shown: &(String, Vec<Key>), page: u64, event: PageEvent, activation: &Activation) {
    let now = host.fresh(id).ok().flatten().filter(|p| p.ready().is_ok() && (&p.stamp, wanted(p)) == (&shown.0, shown.1.as_slice()));
    let Some(p) = now else { return page::close(host, page) }; // Another plugin, or another website: nobody has agreed to that here.
    let (done, press) = match event {
        PageEvent::Button(b) if b.starts_with(REMOVE) => {
            removed(host, id, activation.press, || remove(host, &p, &b[REMOVE.len()..]).map(|()| None))
        }
        // First all of them are looked at, so that nothing is saved when one is wrong.
        PageEvent::Submit { card, values } if card == FORM => match typed_in(&p, &values) {
            Err(e) => (Err(e), activation.press),
            Ok(new) if new.is_empty() => (Ok(Some(vec![])), activation.press),
            Ok(new) => {
                let names: Vec<String> = new.iter().map(|(name, ..)| name.clone()).collect();
                let (done, press) =
                    unlocked(host, id, activation.press, || new.iter().try_for_each(|(name, site, key)| set(host, &p, name, site, key)));
                (done.map(|()| Some(names.clone())), sweep(host, id, &names, press))
            }
        },
        _ => return,
    };
    let Some(p) = host.plugin(id) else { return page::close(host, page) };
    match done {
        Err(problem) => draw(host, &p, page, press, Some(crate::plugins::sentence(problem))),
        Ok(None) => draw(host, &p, page, press, None),
        Ok(Some(names)) => {
            page::close(host, page);
            if let Some(engine) = host.engine().upgrade().filter(|_| !names.is_empty()) {
                let source = Source::Plugin { id: p.id.clone(), why: "you typed a key".into() };
                let out = engine.entry(p.name(), source);
                out.text(&format!("In your keyring now: {}. “plugin secret {}” changes that", names.join(", "), p.id));
                engine.finish(&out, Ok(()));
            }
        }
    }
}

/// The name, the website and the key of those that are new. An error never holds what was typed.
fn typed_in(p: &Plugin, values: &BTreeMap<String, Value>) -> Result<Vec<(String, String, Secret)>, String> {
    let choice = p.choice();
    let mut new = vec![];
    for k in wanted(p) {
        let typed = values.get(&k.name).and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty());
        let named = values.get(&format!("{SITE}{}", k.name)).and_then(Value::as_str);
        let site = if k.host == "*" { host_of(named.unwrap_or_default()) } else { Some(k.host.clone()) };
        let Some(typed) = typed else {
            if k.host == "*" && site.as_deref() != self::site(k, &choice) && !named.unwrap_or_default().trim().is_empty() {
                return Err(format!("{}: type the key too. It was for another website", k.name));
            }
            continue;
        };
        let site = site.ok_or_else(|| format!("{}: which website gets it? Write “example.org”", k.name))?;
        if !LETTERS.contains(&typed.chars().count()) || typed.chars().any(char::is_control) {
            return Err(format!("{}: a key has {} to {} letters and no line breaks", k.name, LETTERS.start(), LETTERS.end()));
        }
        new.push((k.name.clone(), site, Secret::new(typed.into())));
    }
    Ok(new)
}

/// "https://Example.org/x" is "example.org".
fn host_of(text: &str) -> Option<String> {
    let text = text.trim();
    let whole = if text.contains("://") { text.into() } else { format!("https://{text}") };
    let host = Url::parse(&whole).ok()?.host_str()?.to_string();
    (host != "*" && !host.starts_with('*') && is_host_rule(&host)).then_some(host)
}

fn set(host: &Arc<Host>, p: &Arc<Plugin>, name: &str, site: &str, key: &Secret) -> Result<(), String> {
    let (owner, entry) = (owner(&p.id), entry(name, site));
    // Written down first, then the key, and only then it counts. Whatever ends this in the middle, `forget` still finds all of it.
    host.db.to_keyring(&p.id, &entry)?;
    host.secrets.set(&owner, &entry, key)?;
    let mut agreed = false;
    let kept = host.decide(p, |c| {
        agreed = c.active();
        if agreed {
            c.keys.insert(name.into(), site.into());
        }
    });
    kept.and_then(|()| if agreed { Ok(()) } else { p.ready().map(drop).and(Err("the plugin was switched off".into())) })?;
    host.db.empty_cache(&p.id);
    Ok(())
}

/// After `set`: the keys with these names that don't count, such as the one for the website from before, or a new one whose plugin was switched off in
/// that moment. The one that counts does so also when the keyring doesn't want to delete them.
fn sweep(host: &Host, id: &str, names: &[String], press: u64) -> u64 {
    let Ok(Choice { keys: counts, .. }) = host.db.saved_choice(id) else { return press }; // Or the new one would seem to be old.
    let old =
        |e: &String| e.rsplit_once('@').is_some_and(|(n, site)| names.iter().any(|m| m == n) && counts.get(n).is_none_or(|s| s != site));
    if !host.db.in_keyring(id).is_ok_and(|all| all.iter().any(old)) {
        return press;
    }
    let (done, press) = removed(host, id, press, || clear(host, id, old));
    if let (Err(e), Some(engine)) = (done, host.engine().upgrade()) {
        let text = format!(
            "A key of “{}” that isn't used any more is still in your keyring: {e}. The next change of this key tries again",
            clean(id)
        );
        engine.notice(&format!("{} secret {}", manage::COMMAND, clean(id)), vec![Line::toned(&text, Tone::Warn)]);
    }
    press
}

fn remove(host: &Host, p: &Plugin, name: &str) -> Result<(), String> {
    host.decide(p, |c| drop(c.keys.remove(name)))?;
    host.db.empty_cache(&p.id);
    let still = |e| format!("the plugin can't use “{name}” any more, but it is still in your keyring: {e}");
    clear(host, &p.id, |e| e.rsplit_once('@').is_some_and(|(n, _)| n == name)).map_err(still)
}

/// Delete these from the keyring.
fn clear(host: &Host, id: &str, which: impl Fn(&String) -> bool) -> Result<(), String> {
    let owner = owner(id);
    for entry in host.db.in_keyring(id)?.iter().filter(|e| which(e)) {
        host.secrets.remove(&owner, entry)?;
        host.db.gone_from_keyring(id, entry)?;
    }
    Ok(())
}

/// Nothing is left of the plugin, and so no key either. If the keyring doesn't want to, or the user says no there, this is the end of a sentence about
/// it. Which keys these are stays in the database, and the next “plugin forget” tries again.
pub fn forget(host: &Host, id: &str) -> Option<String> {
    if host.db.in_keyring(id).is_ok_and(|all| all.is_empty()) {
        return None;
    }
    let e = removed(host, id, 0, || clear(host, id, |_| true)).0.err()?;
    let which = host.db.in_keyring(id).unwrap_or_default().join(", ");
    Some(format!("its keys are still in your keyring ({which}): {e}. Nothing can use them. “plugin forget {} yes” tries again", clean(id)))
}

/// For “plugin info”: what is planned, which keys there are, and how much it stores.
pub fn state(host: &Host, p: &Plugin) -> Vec<Line> {
    let mut all = vec![];
    let choice = p.choice();
    for k in wanted(p) {
        all.push(match site(k, &choice) {
            Some(site) => Line::toned(&format!("The key “{}” for {site} is in your keyring", k.name), Tone::Dim),
            None => Line::toned(&format!("There is no key “{}” yet. Type “plugin secret {}”", k.name, p.id), Tone::Warn),
        });
    }
    let plans = host.keep(p, false, |db| db.plans(&p.id)).unwrap_or_default();
    if let Some(first) = plans.first() {
        let at = time::format(first.at as f64, "%Y-%m-%d %H:%M", None).unwrap_or_default();
        all.push(Line::toned(&format!("Runs planned: {}, the next one at {at}", plans.len()), Tone::Dim));
    }
    if choice.agreed.is_some() {
        let size = |bytes: usize| {
            if bytes < 100 << 10 { format!("{} KB", bytes.div_ceil(1024)) } else { format!("{:.1} MB", bytes as f64 / 1048576.0) }
        };
        let (store, base) = host.db.sizes(&p.id);
        let base = if base > 0 { format!(", and a database of {}", size(base)) } else { String::new() };
        if store > 0 || !base.is_empty() {
            all.push(Line::toned(&format!("Stores {}{base}", size(store)), Tone::Dim));
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_form_of_a_key() {
        let mut used = Used::default();
        used.add_key("a/B+c~é\"&<ü", "KEY");
        for text in [
            "a/B+c~é\"&<ü", "a%2FB%2Bc%7E%C3%A9%22%26%3C%C3%BC", "a%2fB%2bc%7e%c3%a9%22%26%3c%c3%bc", "a%2FB%2Bc~%C3%A9%22%26%3C%C3%BC",
            "a\\/B+c~é\\\"&<ü", "a/B+c~\\u00e9\\\"&<\\u00fc", "a/B+c~é&quot;&amp;&lt;ü", "YS9CK2N+w6kiJjzDvA==", "YS9CK2N-w6kiJjzDvA",
        ] {
            assert_eq!(used.hide(format!("x{text}y{text}")), "xKEYyKEY", "{text}");
        }
        assert_eq!(used.hide("a/B+c".into()), "a/B+c");
        // One key in another one: the longer goes first.
        let mut used = Used::default();
        used.add_key("abcd", "SHORT");
        used.add_key("abcdef", "LONG");
        assert_eq!(used.hide("abcdef abcd".into()), "LONG SHORT");
        // It can't blow up an answer.
        let mut used = Used::default();
        used.add_key("aaaa", &"x".repeat(60));
        assert!(used.hide("a".repeat(1 << 20)).len() < 1 << 20);
        for n in 0..20 {
            let data: Vec<u8> = (0..n).map(|i: u8| i.wrapping_mul(37)).collect();
            assert_eq!(base64(&data, false).len(), data.len().div_ceil(3) * 4);
        }
        assert_eq!(["", "f", "fo", "foo", "foob"].map(|t| base64(t.as_bytes(), false)), ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]);
    }

    #[test]
    fn what_the_user_calls_a_website() {
        for (typed, host) in
            [("example.org", "example.org"), (" https://Example.org/login?x ", "example.org"), ("a.example.org:443/x", "a.example.org")]
        {
            assert_eq!(host_of(typed).as_deref(), Some(host), "{typed}");
        }
        for bad in [
            "", "*", "*.example.org", "localhost", "127.0.0.1", "192.168.1.1", "https://[::1]/", "printer.local", "x", "https://", "a b",
            "0x7f.1",
        ] {
            assert_eq!(host_of(bad), None, "{bad}");
        }
    }
}
