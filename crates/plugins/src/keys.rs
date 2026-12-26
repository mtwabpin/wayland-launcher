//! Keys for services on the web, `[[secret]]` in plugin.toml. Only the user types one, on a page of the launcher, and it is kept in the keyring.
//! The plugin gets a text that stands for it. The launcher puts the key in its place when a request goes to the one host that the user agreed to,
//! and takes it out of all answers of that host again, in the forms that `forms` knows. More isn't promised, to the user neither: a website that
//! repeats what it was sent in another form, such as backwards, or cut off, gives the key to the plugin. So a key goes to the website that it is for,
//! and nowhere else.
use crate::api::allowed;
use crate::db::Choice;
use crate::forms::{Forms, base64};
use crate::host::{Handler, Host, Plugin};
use crate::manifest::{Key, is_host_rule};
use crate::run::{Run, Stop};
use crate::values::Args;
use crate::{manage, page, time};
use launcher_core::entry::clean;
use launcher_core::page::{Body, Button, Card, Field, Input, Page};
use launcher_core::{Activation, Block, Event, Line, Output, PageEvent, Secret, Source, Tone};
use launcher_http as http;
use serde_json::Value;
use std::collections::BTreeMap;
use std::hash::{BuildHasher, Hasher};
use std::sync::{Arc, Mutex};
use url::Url;
use url::form_urlencoded::byte_serialize;

/// Letters of a key. A shorter one would be found in answers where it only happens to stand. The longest ones of real services are tokens with a
/// signature: a few hundred letters, and 2048 at most where a service names a limit.
const LETTERS: std::ops::RangeInclusive<usize> = 4..=2048;
/// With fewer than this the same is true, only less often. And whoever may send guesses to a website that repeats them, sees which one disappears.
const SHORT: usize = 8;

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

/// What a request took along. The search in its answer needs it.
#[derive(Default)]
pub struct Sent {
    /// The sites of its keys.
    sites: Vec<String>,
    /// The text in `auth` that went out, and how it looks without the keys.
    basic: Option<(String, String)>,
}

/// Put the keys into a request, in the last moment. `auth`: a name and a password for the site, both can be a key. A request with a key in it goes to
/// the site of that key and nowhere else, also after a redirect: `rules` changes.
pub fn fill(
    run: &mut Run,
    r: &mut http::Request,
    auth: Option<(String, String)>,
    rules: &mut Vec<String>,
) -> Result<Result<Sent, String>, Stop> {
    if let Some((bad, _)) = r.headers.iter().find(|(n, v)| shapes(n, v))
        && has_key(run, Url::parse(&r.url).ok().as_ref().and_then(Url::host_str).unwrap_or_default())
    {
        let why = "it can change how the key looks in the answer, and then nobody finds it there";
        return Ok(Err(format!("not allowed: a request to the website of a key can't have this header, {}: {why}", clean(bad))));
    }
    let mut sent = Sent::default();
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
        let (times, whole) = (query.matches(&stand).count(), url.query_pairs().filter(|(_, v)| *v == stand).count());
        url.set_query(None);
        url.set_fragment(None);
        let elsewhere = url.as_str().contains(&stand)
            || r.headers.iter().any(|(n, v)| n.contains(&stand) || v.contains(&stand) && !alone(v, &stand))
            || r.body.as_ref().is_some_and(|b| b.windows(stand.len()).any(|w| w == stand.as_bytes()))
            || times > 1
            || times != whole
            || [&user, &password].iter().any(|t| t.contains(&stand) && **t != stand);
        if elsewhere {
            return Ok(Err(format!(
                "not allowed: the key “{name}” can be the whole value of a header, alone or behind one of the words {}, the whole value of one \
                 parameter in query, or the whole user or password in auth, and nowhere else",
                SCHEMES.join(", ")
            )));
        }
        if password == stand && user.chars().count() > USER {
            return Ok(Err(format!("not allowed: the user in front of the key “{name}” has more than {USER} letters")));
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
        if !query.is_empty() {
            url.set_query(Some(&query.replace(&stand, &byte_serialize(key.as_bytes()).collect::<String>())));
        }
        r.url = url.into();
        for (_, value) in &mut r.headers {
            *value = value.replace(&stand, key);
        }
        (user, password) = (user.replace(&stand, key), password.replace(&stand, key));
        *rules = vec![site.clone()];
        sent.sites.push(site);
    }
    if let Some((u, p)) = auth {
        let basic = |user: &str, password: &str| base64(format!("{user}:{password}").as_bytes());
        let text = basic(&user, &password);
        r.headers.retain(|(n, _)| !n.eq_ignore_ascii_case("authorization"));
        r.headers.push(("Authorization".into(), format!("Basic {text}")));
        sent.basic = Some((text, basic(&u, &p))).filter(|_| !sent.sites.is_empty()); // The second one is as the plugin would write it.
    }
    Ok(Ok(sent))
}

/// Words that services want before a key. It is a fixed list, because what the plugin writes there moves the key: a website that repeats only the
/// start of a long value would cut the key off where the plugin wants, and so give it away letter by letter. For the same reason a user before a key
/// has a limit. “Basic” isn't among them: the website takes what stands behind it apart, and repeats that. `auth` is for it.
const SCHEMES: [&str; 11] =
    ["Bearer", "Token", "Bot", "ApiKey", "Api-Key", "Key", "OAuth", "Client-ID", "DeepL-Auth-Key", "GenieKey", "SSWS"];
const USER: usize = 100;

/// Is the value of this header the key, alone or behind one of these words?
fn alone(value: &str, stand: &str) -> bool {
    let word = |before: &str| before.strip_suffix(' ').is_some_and(|w| SCHEMES.iter().any(|s| s.eq_ignore_ascii_case(w)));
    value.strip_suffix(stand).is_some_and(|before| before.is_empty() || word(before))
}

/// Headers with which the plugin could choose the form of the answer: only a part of it, other letters for the same text, or packed.
fn shapes(name: &str, value: &str) -> bool {
    let (name, value) = (name.to_ascii_lowercase(), value.to_ascii_lowercase());
    let has = |part: &str| name.contains(part);
    let other = |set: &str| !set.trim_start_matches([' ', '=', '"', '\'']).starts_with("utf-8");
    (has("accept-") && name != "accept-language")
        || (has("range") && name != "content-range")
        || has("charset")
        || has("encod")
        || value.split("charset").skip(1).any(other)
        || ["utf-16", "utf-32", "utf-7", "utf16", "utf32", "utf7"].iter().any(|u| value.contains(u))
}

/// Keys that were typed or used since the launcher started, by plugin, each with its name and site. Also one that the user has changed or taken away
/// since then: its website may still have it. Only in memory.
#[derive(Default)]
pub struct Known(Mutex<BTreeMap<String, Vec<(String, Secret)>>>);

impl Known {
    fn add(&self, plugin: &str, entry: String, key: Secret) {
        let mut all = self.0.lock().unwrap();
        let mine = all.entry(plugin.into()).or_default();
        if !mine.iter().any(|(e, k)| *e == entry && *k == key) {
            mine.push((entry, key));
        }
    }
    fn of(&self, plugin: &str) -> Vec<(String, Secret)> {
        self.0.lock().unwrap().get(plugin).cloned().unwrap_or_default()
    }
}

/// Is this the website of a key that the plugin has, or had?
fn has_key(run: &Run, host: &str) -> bool {
    let same = |site: &str| site.trim_end_matches('.') == host.trim_end_matches('.');
    run.plugin.choice().keys.values().any(|site| same(site))
        || run.host.known.of(&run.plugin.id).iter().any(|(e, _)| e.rsplit_once('@').is_some_and(|(_, site)| same(site)))
}

/// Keys from before the launcher started. Only when the keyring is open: nobody is asked for this, and no request fails because of it.
fn learn(run: &mut Run) -> Result<(), Stop> {
    if std::mem::replace(&mut run.used.looked, true) {
        return Ok(());
    }
    let (host, id) = (run.host.clone(), run.plugin.id.clone());
    run.slowly(move || {
        let owner = owner(&id);
        if host.secrets.locked(&owner) == Ok(false) {
            let all = host.secrets.all(&owner).unwrap_or_default();
            all.into_iter().for_each(|(entry, key)| host.known.add(&id, entry, key));
        }
    })
}

/// What goes out of an answer: every key of the plugin whose website was asked for it, also when this request had none. The website can have kept a
/// key from an earlier one.
#[derive(Default)]
pub struct Search {
    forms: Forms,
    /// It comes from the website of a key, or went through it.
    here: bool,
    /// The keyring is locked, so nobody knows a key that the website may have from an earlier day. Such an answer isn't kept.
    pub blind: bool,
}

impl Search {
    /// `seen`: every host on the way, or a redirect from another host would be a way around this.
    pub fn new(run: &mut Run, sent: &Sent, seen: &[String]) -> Result<Search, Stop> {
        // Not in the answers of other websites, though that looks safer: a plugin with a server of its own could load lists of words from there,
        // millions of them, and see which one is missing. That is how passwords are found out.
        let asked = |site: &str| seen.iter().chain(&sent.sites).any(|host| host == site.trim_end_matches('.'));
        let set = run.plugin.choice().keys.into_iter().filter(|(_, site)| asked(site));
        let set: Vec<String> = set.map(|(name, site)| entry(&name, &site)).collect();
        let blind = |run: &Run| {
            let known = run.host.known.of(&run.plugin.id);
            set.iter().any(|e| !known.iter().any(|(k, _)| k == e))
        };
        if blind(run) {
            learn(run)?;
        }
        let mut search = Search { here: !set.is_empty(), blind: blind(run), ..Search::default() };
        for (entry, key) in run.host.known.of(&run.plugin.id) {
            let Some((name, site)) = entry.rsplit_once('@').filter(|(_, site)| asked(site)) else { continue };
            let stand = run.keys.iter().find(|k| k.name == name && k.site == site).map_or("…", |k| &k.stand);
            search.forms.add_key(key.reveal(), stand);
            search.here = true;
        }
        if let Some((text, shown)) = &sent.basic {
            search.forms.add_base64(text, shown);
        }
        Ok(search)
    }

    /// From the website of a key only text in which a key can be found.
    pub fn readable(&self, answer: http::Answer<Vec<u8>>) -> Result<http::Answer, String> {
        let http::Answer { status, headers, body } = answer;
        let body = match String::from_utf8(body) {
            Ok(body) if !self.here || !body.contains('\0') => body,
            Err(e) if !self.here => String::from_utf8_lossy(e.as_bytes()).into_owned(),
            _ => {
                let why = "The website of a key has to send that, or nobody could take the key out of it";
                return Err(format!("not allowed: the answer isn't text in UTF-8. {why}"));
            }
        };
        Ok(http::Answer { status, headers, body })
    }

    /// A text without them. When the time of the run is over before all of it was looked at, the run ends, and the plugin gets nothing.
    pub fn hide(&self, run: &Run, text: String) -> Result<String, Stop> {
        let late = "there was no time left to look for your keys in the answer of the website, so the plugin doesn't get it. It has to ask for less";
        self.forms.hide(text, &|| run.goes_on()).ok_or_else(|| run.stopped().unwrap_or(Stop::Error(late.into())))
    }
}

/// Get it from the keyring.
fn read(run: &mut Run, i: usize) -> Result<Result<(), String>, Stop> {
    let k = &run.keys[i];
    if k.key.is_some() {
        return Ok(Ok(()));
    }
    let (host, id, user, press) = (run.host.clone(), run.plugin.id.clone(), run.user.is_some(), run.activation.press);
    let (name, entry) = (k.name.clone(), entry(&k.name, &k.site));
    let place = entry.clone();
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
            run.host.known.add(&run.plugin.id, place, key.clone());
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
const TOO_SHORT: &str = "the plugin could find it out by trying, and answers lose whatever only looks like it";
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
            show(host, p, press);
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

/// Whether this is the sentence for a computer without a keyring. The calendar tells it apart in the same way.
fn nobody(problem: &str) -> bool {
    problem.starts_with("there is no keyring")
}
/// Why a key is still in the keyring. "There is no keyring to keep it in" would be the wrong answer to that.
fn still(problem: String) -> String {
    if nobody(&problem) { "no keyring is running now".into() } else { problem }
}

fn show(host: &Arc<Host>, p: &Arc<Plugin>, press: u64) {
    // Without a keyring the user reads that before they type a key, and not after it. This never asks them anything.
    let problem = host.secrets.locked(&owner(&p.id)).err().filter(|e| nobody(e)).map(crate::plugins::sentence);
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
            help: format!("Goes only to {to}. The plugin says: {}", k.about),
            warn: String::new(),
            input,
        });
        if site.is_some() {
            buttons.push(Button { id: format!("{REMOVE}{}", k.name), label: format!("Remove {}", k.name), tone: Tone::Error });
        }
    }
    let about = [
        "The keys stay in your keyring. The launcher puts them into the plugin's requests to the websites named here, and the plugin doesn't get them \
         from it."
            .to_string(),
        "Use a key or token made for this plugin, not a password that you use elsewhere.".into(),
        "If its website sends a key back, its usual forms are taken out of the answer. A website that writes it in another way, or \
         shows only a part of it, could give it away."
            .into(),
        format!("A key with fewer than {SHORT} letters is too short for that: {TOO_SHORT}."),
    ];
    let text = problem.iter().map(|t| Line::toned(t, Tone::Error)).chain(about.iter().map(|t| Line::plain(t))).collect();
    let card = |id: &str, body| Card { id: id.into(), title: String::new(), column: 0, body };
    if let Some(engine) = host.engine().upgrade() {
        let page = Page {
            id,
            press,
            by: "Keys in your keyring".into(),
            title: format!("Keys for {}", p.quoted()),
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
    let mut short = vec![];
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
                short = new.iter().filter(|(.., key)| key.reveal().chars().count() < SHORT).map(|(name, ..)| format!("“{name}”")).collect();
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
                if !short.is_empty() {
                    let text = format!(
                        "{}: a key with fewer than {SHORT} letters is too short to be kept from the plugin: {TOO_SHORT}",
                        short.join(", ")
                    );
                    out.block(Block::Text(vec![Line::toned(&text, Tone::Warn)]));
                }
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
    // Where nobody can keep it, there is nothing to write down, and nothing to tidy up later.
    if let Some(e) = host.secrets.locked(&owner).err().filter(|e| nobody(e)) {
        return Err(e);
    }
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
    host.known.add(&p.id, entry, key.clone());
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
    // Without a keyring the page has said so already.
    if let (Some(e), Some(engine)) = (done.err().filter(|e| !nobody(e)), host.engine().upgrade()) {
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
    let left = |e| format!("the plugin can't use “{name}” any more, but it is still in your keyring: {}", still(e));
    clear(host, &p.id, |e| e.rsplit_once('@').is_some_and(|(n, _)| n == name)).map_err(left)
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
    let e = still(removed(host, id, 0, || clear(host, id, |_| true)).0.err()?);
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
    fn headers_that_shape_the_answer() {
        for (name, value) in [
            ("Accept-Charset", "utf-8"),
            ("accept-encoding", "identity"),
            ("Range", "bytes=0-3"),
            ("If-Range", "x"),
            ("X-Accept-Charset", "x"),
            ("X-Goog-Encode-Response-If-Executable", "base64"),
            ("Accept", "text/plain; charset=utf-16"),
            ("Accept", "text/plain;charset = \"ibm037\""),
            ("Content-Type", "application/json; charset=UTF-16LE"),
            ("X-Output", "UTF-7"),
        ] {
            assert!(shapes(name, value), "{name}: {value}");
        }
        for (name, value) in [
            ("Accept", "application/vnd.github+json"),
            ("Accept", "text/html;q=0.5, */*"),
            ("Accept-Language", "de, en;q=0.5"),
            ("X-Api-Key", "x"),
            ("Content-Type", "application/json; charset=utf-8"),
            ("Content-Type", "text/plain; charset=\"UTF-8\""),
            ("If-None-Match", "x"),
        ] {
            assert!(!shapes(name, value), "{name}: {value}");
        }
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
