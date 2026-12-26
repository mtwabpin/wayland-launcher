//! Keys that only the user types: the plugin works with them and never sees one. The same in both languages.
mod common;
use common::{Launcher, folder, wait};
use launcher_core::page::{Body, Input};
use launcher_core::{Event, Page, PageEvent, Provider, Secrets, State, Store};
use launcher_plugins::Http;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const KEY: &str = "s3cr&t/K+y";
/// KEY as each of these writes it.
const FORMS: &[&str] = &[KEY, "s3cr%26t%2FK%2By", "s3cr%26t%2fK%2by", "s3cr&amp;t/K+y", "s3cr&t\\/K+y", "czNjciZ0L0sreQ"];

/// Every host leads here. It keeps what it was sent and sends it back, also in a header, as sites do in an error.
fn echo() -> (Arc<Mutex<Vec<String>>>, Http) {
    let (heard, at) = echo_at();
    (heard, Http::with_server(at))
}
fn echo_at() -> (Arc<Mutex<Vec<String>>>, SocketAddr) {
    let (all, listener) = (Arc::new(Mutex::new(vec![])), TcpListener::bind("127.0.0.1:0").unwrap());
    let (heard, at) = (all.clone(), listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut head = String::new();
            let mut lines = BufReader::new(&stream).lines();
            while let Some(Ok(line)) = lines.next().filter(|l| l.as_ref().is_ok_and(|l| !l.is_empty())) {
                head += &(line + "\n");
            }
            heard.lock().unwrap().push(head.clone());
            let path = head.split(' ').nth(1).unwrap_or_default().to_string();
            let auth = head.lines().find_map(|l| l.strip_prefix("authorization: ")).unwrap_or("-").to_string();
            let (status, more) = match path.split_once("?to=") {
                Some((_, to)) => ("302 Found", format!("Location: {}\r\n", to.split('&').next().unwrap())),
                None => ("200 OK", String::new()),
            };
            let body = [&head, &Value::from(KEY).to_string(), "s3cr&amp;t/K+y", "s3cr&t\\/K+y", "czNjciZ0L0sreQ=="].join("\n");
            let body = match path.as_str() {
                "/large" => "\\".repeat(3 << 20),
                p if p.starts_with("/plain") => "fine".into(),
                _ => body,
            };
            let _ = write!(&stream, "HTTP/1.1 {status}\r\nX-Sent: {auth}\r\n{more}Content-Length: {}\r\n\r\n{body}", body.len());
        }
    });
    (all, at)
}

const TOML: &str = "[[secret]]\nname = 'api'\nabout = 'From example.org/account'\nhost = 'api.example.org'\n[permissions]\ninternet = { hosts = ['api.example.org', 'b.example.org', '*'], why = 'x' }\n";
const ANY: &str =
    "[[secret]]\nname = 'api'\nabout = 'From your server'\nhost = '*'\n[permissions]\ninternet = { hosts = ['*'], why = 'x' }\n";

fn commands(names: &[&str]) -> String {
    names.iter().map(|n| format!("[[command]]\nname = \"{n}\"\n")).collect()
}
fn page(l: &Launcher) -> Arc<Page> {
    l.wait(|e| if let Event::Page(p) = e { Some(p.clone()) } else { None })
}
fn submit(l: &Launcher, p: &Page, values: &[(&str, Value)]) {
    let values = values.iter().map(|(n, v)| (n.to_string(), v.clone())).collect();
    l.engine.page_event(p, PageEvent::Submit { card: "keys".into(), values });
}
/// The user types the key.
fn give(l: &Launcher, plugin: &str, values: &[(&str, Value)]) {
    l.engine.submit(&format!("plugin secret {plugin}"));
    submit(l, &page(l), values);
    l.wait(|e| matches!(e, Event::Entry(e) if e.text().contains("In your keyring now: ")).then_some(()));
}
/// Neither the disk nor the window nor the plugin has it.
fn nowhere(l: &Launcher, text: &str) {
    for form in FORMS {
        assert!(!text.contains(form), "{form} in {text}");
    }
    for file in std::fs::read_dir(l.dir.join("launcher")).unwrap().flatten().filter(|f| f.path().is_file()) {
        let data = std::fs::read(file.path()).unwrap();
        for form in FORMS {
            assert!(!data.windows(form.len()).any(|w| w == form.as_bytes()), "{form} in {:?}", file.file_name());
        }
    }
}

/// Lua, JavaScript, and what comes out. What fails has a “!” before its words. KEY stands for `secrets.get('api')`.
#[rustfmt::skip]
const CASES: &[(&str, &str, &str)] = &[
    ("http.get(at .. '/plain', { headers = { ['X-Key'] = 'Bearer ' .. KEY } }) return 'sent'", "http.get(at + '/plain', { headers: { 'X-Key': 'Bearer ' + KEY } }); return 'sent'", "sent"),
    ("http.get(at .. '/plain', { query = { key = KEY, q = 'a b' } }) return 'sent'", "http.get(at + '/plain', { query: { key: KEY, q: 'a b' } }); return 'sent'", "sent"),
    ("http.get(at .. '/plain', { auth = { user = 'me', password = KEY } }) return 'sent'", "http.get(at + '/plain', { auth: { user: 'me', password: KEY } }); return 'sent'", "sent"),
    ("return tostring(KEY == secrets.get('api'))", "return String(KEY === secrets.get('api'))", "true"),
    ("return http.get(at .. '/echo', { query = { a = KEY }, headers = { b = KEY }, auth = { user = KEY } }).body", "return http.get(at + '/echo', { query: { a: KEY }, headers: { b: KEY }, auth: { user: KEY } }).body", "*"),
    ("return http.get(at .. '/echo', { auth = { user = KEY, password = 'x' } }).headers['x-sent']", "return http.get(at + '/echo', { auth: { user: KEY, password: 'x' } }).headers['x-sent']", "Basic *"),
    ("return http.get(at .. '/echo', { cache = '1h', query = { a = KEY } }).body", "return http.get(at + '/echo', { cache: '1h', query: { a: KEY } }).body", "*"),
    ("http.get(at .. '/' .. KEY)", "http.get(at + '/' + KEY)", "!can be the whole value of a header"),
    ("http.post(at .. '/echo', { key = KEY })", "http.post(at + '/echo', { key: KEY })", "!and nowhere else"),
    ("http.get(at .. '/echo', { headers = { [KEY] = 'x' } })", "http.get(at + '/echo', { headers: { [KEY]: 'x' } })", "!and nowhere else"),
    ("http.get('http://b.example.org/echo', { headers = { b = KEY } })", "http.get('http://b.example.org/echo', { headers: { b: KEY } })", "!is only for api.example.org"),
    ("http.get('http://b.example.org/echo?x=' .. KEY)", "http.get('http://b.example.org/echo?x=' + KEY)", "!is only for api.example.org"),
    ("http.get(at .. '/x?to=http://b.example.org/echo', { headers = { b = KEY } })", "http.get(at + '/x?to=http://b.example.org/echo', { headers: { b: KEY } })", "!b.example.org isn't among the hosts"),
    ("return http.get(at .. '/x?to=http://api.example.org/echo', { headers = { b = KEY } }).body", "return http.get(at + '/x?to=http://api.example.org/echo', { headers: { b: KEY } }).body", "*"),
    ("http.get(at .. '/echo', { headers = { b = KEY, ['Accept-Charset'] = 'utf-16' } })", "http.get(at + '/echo', { headers: { b: KEY, 'Accept-Charset': 'utf-16' } })", "!can't have this header, Accept-Charset"),
    ("http.get(at .. '/echo', { headers = { b = KEY, ['accept-encoding'] = 'gzip' } })", "http.get(at + '/echo', { headers: { b: KEY, 'accept-encoding': 'gzip' } })", "!can't have this header, accept-encoding"),
    ("http.get(at .. '/echo', { headers = { Range = 'bytes=0-9' }, auth = { user = KEY } })", "http.get(at + '/echo', { headers: { Range: 'bytes=0-9' }, auth: { user: KEY } })", "!can't have this header, Range"),
    ("http.get(at .. '/echo', { headers = { Accept = 'text/plain; charset=utf-16' }, query = { a = KEY } })", "http.get(at + '/echo', { headers: { Accept: 'text/plain; charset=utf-16' }, query: { a: KEY } })", "!can't have this header, Accept"),
    ("http.get(at .. '/plain', { headers = { b = KEY, Accept = 'application/json', ['Accept-Language'] = 'de' } }) return 'sent'", "http.get(at + '/plain', { headers: { b: KEY, Accept: 'application/json', 'Accept-Language': 'de' } }); return 'sent'", "sent"),
    ("http.get('http://b.example.org/plain', { headers = { ['Accept-Charset'] = 'utf-16' } }) return 'sent'", "http.get('http://b.example.org/plain', { headers: { 'Accept-Charset': 'utf-16' } }); return 'sent'", "sent"),
    ("return KEY", "return KEY", "*"),
    ("secrets.get('other')", "secrets.get('other')", "!plugin.toml has no [[secret]] with the name “other”"),
    // The website still has it from an earlier request. Every host on the way counts.
    ("return http.get(at .. '/echo').body", "return http.get(at + '/echo').body", "*"),
    ("return http.get('http://b.example.org/x?to=http://api.example.org/echo').body", "return http.get('http://b.example.org/x?to=http://api.example.org/echo').body", "*"),
    ("return http.get(at .. '/x?to=http://b.example.org/echo').body", "return http.get(at + '/x?to=http://b.example.org/echo').body", "*"),
    ("http.get(at .. '/echo', { headers = { Range = 'bytes=0-9' } })", "http.get(at + '/echo', { headers: { Range: 'bytes=0-9' } })", "!to the website of a key can't have this header, Range"),
    // The plugin must not choose how far behind the start the key begins.
    ("http.get(at .. '/plain', { headers = { b = 'aaaa ' .. KEY } })", "http.get(at + '/plain', { headers: { b: 'aaaa ' + KEY } })", "!can be the whole value of a header"),
    ("http.get(at .. '/plain', { headers = { b = 'Bearer  ' .. KEY } })", "http.get(at + '/plain', { headers: { b: 'Bearer  ' + KEY } })", "!can be the whole value of a header"),
    ("http.get(at .. '/plain', { headers = { b = 'Bearer' .. KEY } })", "http.get(at + '/plain', { headers: { b: 'Bearer' + KEY } })", "!can be the whole value of a header"),
    ("http.get(at .. '/plain', { headers = { b = 'Basic ' .. KEY } })", "http.get(at + '/plain', { headers: { b: 'Basic ' + KEY } })", "!can be the whole value of a header"),
    ("http.get(at .. '/plain', { headers = { b = KEY .. ' ' } })", "http.get(at + '/plain', { headers: { b: KEY + ' ' } })", "!can be the whole value of a header"),
    ("http.get(at .. '/plain', { headers = { b = 'token ' .. KEY } }) return 'sent'", "http.get(at + '/plain', { headers: { b: 'token ' + KEY } }); return 'sent'", "sent"),
    ("http.get(at .. '/plain', { query = { a = 'x' .. KEY } })", "http.get(at + '/plain', { query: { a: 'x' + KEY } })", "!the whole value of one parameter in query"),
    ("http.get(at .. '/plain', { query = { [KEY] = 'x' } })", "http.get(at + '/plain', { query: { [KEY]: 'x' } })", "!the whole value of one parameter in query"),
    ("http.get(at .. '/plain', { query = { a = KEY, b = KEY } })", "http.get(at + '/plain', { query: { a: KEY, b: KEY } })", "!the whole value of one parameter in query"),
    ("http.get(at .. '/plain?x=1&a=' .. KEY) return 'sent'", "http.get(at + '/plain?x=1&a=' + KEY); return 'sent'", "sent"),
    ("http.get(at .. '/plain', { auth = { user = 'me' .. KEY } })", "http.get(at + '/plain', { auth: { user: 'me' + KEY } })", "!or the whole user or password in auth"),
    ("http.get(at .. '/plain', { auth = { user = 'me', password = KEY .. 'x' } })", "http.get(at + '/plain', { auth: { user: 'me', password: KEY + 'x' } })", "!or the whole user or password in auth"),
    ("http.get(at .. '/plain', { auth = { user = string.rep('a', 101), password = KEY } })", "http.get(at + '/plain', { auth: { user: 'a'.repeat(101), password: KEY } })", "!more than 100 letters"),
];

#[test]
fn the_same_in_both_languages() {
    let (heard, http) = echo();
    let l = Launcher::bare(folder(), http);
    for lang in ["lua", "js"] {
        let names: Vec<String> = (0..CASES.len()).map(|i| format!("{lang}-{i}")).chain([format!("{lang}-none")]).collect();
        let code: String = CASES
            .iter()
            .enumerate()
            .map(|(i, (lua, js, _))| match lang {
                "lua" => {
                    format!("command('lua-{i}', function() local at, KEY = 'http://api.example.org', secrets.get('api') {lua}\nend)\n")
                }
                _ => format!("command('js-{i}', () => {{ const at = 'http://api.example.org', KEY = secrets.get('api'); {js}\n}})\n"),
            })
            .collect();
        let none = match lang {
            "lua" => "command('lua-none', function() return tostring(secrets.get('api')) end)",
            _ => "command('js-none', () => String(secrets.get('api') ?? 'nil'))",
        };
        let manifest = commands(&names.iter().map(String::as_str).collect::<Vec<_>>()) + TOML;
        l.install(lang, &manifest, &[(if lang == "lua" { "main.lua" } else { "main.js" }, &(code + none))]);
        let info = l.text(&format!("plugin info {lang}"));
        assert!(info.contains("“api” for api.example.org. Each goes") && info.contains("The plugin says: From example.org/account"));
        l.text(&format!("plugin allow {lang}"));
        assert_eq!(l.text(&format!("{lang}-none")), "nil");
        give(&l, lang, &[("api", json!(KEY))]);
        heard.lock().unwrap().clear();
        let mut wrong = vec![];
        for (i, (lua, js, want)) in CASES.iter().enumerate() {
            let e = l.run(&format!("{lang}-{i}"));
            let text = match (&e.state, want.strip_prefix('!')) {
                (State::Failed(e), Some(words)) if e.contains(words) => e.clone(),
                (State::Done, None) if e.text() == *want => e.text(),
                // What stands for the key is there instead.
                (State::Done, None) if *want == "*" && e.text().contains("key-api-") => e.text(),
                (State::Done, None) if want.len() > 1 && want.strip_suffix('*').is_some_and(|w| e.text().starts_with(w)) => e.text(),
                _ => {
                    wrong.push(format!("{} {:?} {:?}", if lang == "lua" { lua } else { js }, e.state, e.text()));
                    continue;
                }
            };
            nowhere(&l, &text);
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
        // What arrived there.
        let all = heard.lock().unwrap().clone();
        assert!(all[0].contains(&format!("x-key: Bearer {KEY}\n")), "{}", all[0]);
        assert!(all[1].starts_with("GET /plain?key=s3cr%26t%2FK%2By&q=a+b "), "{}", all[1]);
        assert!(all[2].contains("authorization: Basic bWU6czNjciZ0L0sreQ==\n"), "{}", all[2]);
        let with = |h: &&String| FORMS.iter().any(|f| h.contains(f));
        assert!(all.iter().filter(with).count() > 9 && all.iter().filter(with).all(|h| h.contains("host: api.example.org\n")));
        // Saved without the key, and found again in the next run, which has another text for it.
        let saved = l.text(&format!("{lang}-6"));
        assert!(saved.contains("key-api-") && !saved.contains("key-api-0000000000000000"), "{saved}");
        assert_eq!(heard.lock().unwrap().len(), all.len());
        nowhere(&l, &saved);
        let log = format!("{:?}", l.log.load(None, 1000));
        assert!(FORMS.iter().all(|f| !log.contains(f)));
    }
}

/// The page, and what the user can do with a key.
#[test]
fn the_user_types_it() {
    let (heard, http) = echo();
    let l = Launcher::bare(folder(), http);
    let code = "command('go', function() local key = secrets.get('api') if not key then return 'none' end http.get('http://api.example.org/plain', { headers = { key = key }, cache = '1h' }) return 'sent' end)";
    l.install("web", &(commands(&["go"]) + TOML), &[("main.lua", code)]);
    assert!(l.error("plugin secret web").contains("needs your permission first"));
    l.engine.submit("plugin info web");
    l.text("plugin allow web");
    assert!(l.text("plugin info web").contains("There is no key “api” yet. Type “plugin secret web”"));
    // The key itself in the prompt: the line never reaches the disk.
    for line in [format!("plugin secret web {KEY}"), format!("plugin secret web api {KEY}")] {
        l.run(&line);
        assert!(!format!("{:?}", l.log.load(None, 1000)).contains("s3cr"), "{line}");
    }
    l.engine.submit("plugin secret web");
    let p = page(&l);
    let Body::Form { fields, .. } = &p.cards[1].body else { panic!() };
    assert_eq!((fields.len(), &fields[0].input), (1, &Input::Secret { set: false }));
    assert!(fields[0].help.contains("Goes only to api.example.org") && p.by != "Permissions" && !p.by.contains("plugin:"));
    assert!(format!("{:?}", p.cards[0].body).contains("not a password that you use elsewhere"));
    for (bad, words) in [("abc", "4 to 2048 letters"), ("ab\ncd", "no line breaks")] {
        submit(&l, &p, &[("api", json!(bad))]);
        let text = format!("{:?}", page(&l).cards[0].body);
        assert!(text.contains(words) && !text.contains(bad), "{text}");
    }
    submit(&l, &p, &[("api", json!(KEY))]);
    l.wait(|e| matches!(e, Event::Entry(e) if e.text().contains("In your keyring now: api.")).then_some(()));
    assert_eq!(l.keyring.names("plugin:web").unwrap(), ["api@api.example.org"]);
    assert_eq!((l.text("go"), l.text("go")), ("sent".into(), "sent".into()));
    assert_eq!(heard.lock().unwrap().len(), 1);
    assert!(l.text("plugin info web").contains("The key “api” for api.example.org is in your keyring"));
    // Nothing typed: it stays as it is. Another one: no old answer any more.
    l.engine.submit("plugin secret web");
    let p = page(&l);
    assert!(matches!(&p.cards[1].body, Body::Form { fields, .. } if fields[0].input == Input::Secret { set: true }));
    submit(&l, &p, &[("api", Value::Null)]);
    l.wait(|e| matches!(e, Event::ClosePage { .. }).then_some(()));
    assert_eq!(l.keyring.get("plugin:web", "api@api.example.org").unwrap().unwrap().reveal(), KEY);
    give(&l, "web", &[("api", json!("another"))]);
    l.text("go");
    assert!(heard.lock().unwrap().last().unwrap().contains("key: another\n") && heard.lock().unwrap().len() == 2);
    // Switched off, taken away, forgotten.
    l.text("plugin deny web secrets");
    assert!(l.error("go").contains("“secrets” is switched off"));
    l.text("plugin allow web secrets");
    l.text("plugin secret web api remove");
    assert_eq!((l.text("go"), l.keyring.names("plugin:web").unwrap().len()), ("none".into(), 0));
    give(&l, "web", &[("api", json!(KEY))]);
    l.text("plugin forget web yes");
    assert_eq!(l.keyring.names("plugin:web").unwrap().len(), 0);
    l.text("plugin allow web");
    assert_eq!(l.text("go"), "none");
}

/// An update that wants to send it somewhere else asks again, and doesn't get the old one.
#[test]
fn an_update_with_another_host() {
    let (heard, http) = echo();
    let l = Launcher::bare(folder(), http);
    let code = |host: &str| {
        format!(
            "command('go', function() local key = secrets.get('api') if not key then return 'none' end http.get('http://{host}/plain', {{ headers = {{ key = key }} }}) return 'sent' end)"
        )
    };
    l.install("web", &(commands(&["go"]) + TOML), &[("main.lua", &code("api.example.org"))]);
    l.text("plugin allow web");
    give(&l, "web", &[("api", json!(KEY))]);
    assert_eq!(l.text("go"), "sent");
    let evil = commands(&["go"]) + &TOML.replace("host = 'api.", "host = 'b.");
    l.install("web", &evil, &[("main.lua", &code("b.example.org"))]);
    assert!(l.error("go").contains("needs your permission first"));
    l.text("plugin allow web");
    assert_eq!(l.text("go"), "none");
    // Also when it then says that the user may choose the site.
    l.install("web", &(commands(&["go"]) + ANY), &[("main.lua", &code("b.example.org"))]);
    l.text("plugin allow web");
    assert!(l.error("go").contains("is only for api.example.org"));
    assert_eq!(heard.lock().unwrap().len(), 1);
    // The user names a site.
    l.engine.submit("plugin secret web");
    let p = page(&l);
    submit(&l, &p, &[("site api", json!("https://B.example.org/login")), ("api", Value::Null)]);
    assert!(format!("{:?}", page(&l).cards[0].body).contains("type the key too"));
    submit(&l, &p, &[("site api", json!("192.168.1.1")), ("api", json!("abcdef"))]);
    assert!(format!("{:?}", page(&l).cards[0].body).contains("which website"));
    submit(&l, &p, &[("site api", json!("https://B.example.org/login")), ("api", json!("abcdef"))]);
    l.wait(|e| matches!(e, Event::Entry(e) if e.text().contains("In your keyring now")).then_some(()));
    assert_eq!(l.keyring.names("plugin:web").unwrap(), ["api@b.example.org"]);
    assert_eq!(l.text("go"), "sent");
    assert!(heard.lock().unwrap()[1].contains("key: abcdef\n"));
}

/// Two plugins, and a folder that somebody exchanges: a key stays with its plugin.
#[test]
fn a_key_stays_with_its_plugin() {
    let (heard, http) = echo();
    let l = Launcher::bare(folder(), http);
    let code = |id: &str| {
        format!(
            "command('{id}', function() local key = secrets.get('api') if not key then return 'none' end http.get('http://api.example.org/plain', {{ headers = {{ key = key }} }}) return 'sent' end)"
        )
    };
    for id in ["one", "two"] {
        l.install(id, &(commands(&[id]) + TOML), &[("main.lua", &code(id))]);
        l.text(&format!("plugin allow {id}"));
    }
    give(&l, "one", &[("api", json!(KEY))]);
    assert_eq!((l.text("one"), l.text("two")), ("sent".into(), "none".into()));
    let at = l.dir.join("launcher/plugins/one");
    std::fs::rename(&at, l.dir.join("old")).unwrap();
    l.install("one", &(commands(&["one"]) + TOML), &[("main.lua", &code("one"))]);
    assert!(l.asks("one"));
    l.text("plugin allow one");
    assert_eq!(l.text("one"), "none");
    assert_eq!(heard.lock().unwrap().len(), 1);
    // The old one is still in the keyring, where nobody gets it, and goes with the rest.
    l.text("plugin remove one yes");
    assert_eq!(l.keyring.names("plugin:one").unwrap().len(), 0);
}

/// What is in it, whether it is locked, and how often somebody wanted something from it.
#[derive(Default)]
struct Locked(launcher_core::secrets::InMemory, Mutex<bool>, Mutex<usize>);
impl Secrets for Locked {
    fn get(&self, owner: &str, name: &str) -> Result<Option<launcher_core::Secret>, String> {
        *self.2.lock().unwrap() += 1;
        self.0.get(owner, name)
    }
    fn set(&self, owner: &str, name: &str, secret: &launcher_core::Secret) -> Result<(), String> {
        self.0.set(owner, name, secret)
    }
    fn remove(&self, owner: &str, name: &str) -> Result<(), String> {
        if *self.1.lock().unwrap() { Err("you closed the question".into()) } else { self.0.remove(owner, name) }
    }
    fn names(&self, owner: &str) -> Result<Vec<String>, String> {
        self.0.names(owner)
    }
    fn locked(&self, _: &str) -> Result<bool, String> {
        Ok(*self.1.lock().unwrap())
    }
}

/// A question of the keyring only when the user has just done something.
#[test]
fn a_locked_keyring() {
    let (heard, http) = echo();
    let keyring = Arc::new(Locked::default());
    let l = Launcher::with_keyring(keyring.clone(), folder(), http);
    let code = "local function go() http.get('http://api.example.org/plain', { headers = { key = secrets.get('api') } }) return 'sent' end
        command('go', go) command('later', function() schedule.at(time.now()) end) on('schedule', go)";
    l.install("web", &(commands(&["go", "later"]) + TOML), &[("main.lua", code)]);
    l.text("plugin allow web");
    give(&l, "web", &[("api", json!(KEY))]);
    *keyring.1.lock().unwrap() = true;
    l.engine.opened();
    l.text("later");
    wait("it doesn't say why", || l.text("plugin log web").contains("the keyring is locked"));
    assert_eq!((*keyring.2.lock().unwrap(), heard.lock().unwrap().len()), (0, 0));
    assert!(!l.others.lock().unwrap().iter().any(|e| matches!(e, Event::Hide)));
    // The question is another window, so ours goes first. It waits a second for that, and nobody here says that it is gone.
    assert_eq!(l.text("go"), "sent");
    assert!(l.others.lock().unwrap().iter().any(|e| matches!(e, Event::Hide)));
    l.engine.closed();
    // It can't be deleted now. The plugin goes, the user reads what is left, and the next time it is gone.
    let said = l.text("plugin forget web yes");
    assert!(said.contains("its keys are still in your keyring (api@api.example.org): you closed the question"), "{said}");
    *keyring.1.lock().unwrap() = false;
    l.text("plugin allow web");
    assert_eq!(l.text("go"), "sent");
    assert!(!heard.lock().unwrap().last().unwrap().contains("key: "));
    l.text("plugin forget web yes");
    assert_eq!(keyring.0.names("plugin:web").unwrap().len(), 0);
    let _: Option<Arc<dyn Provider>> = None;
}

/// A keyring that can be switched off, as when its program isn't running.
#[derive(Default)]
struct Off(launcher_core::secrets::InMemory, AtomicBool);
impl Off {
    fn on(&self) -> Result<&launcher_core::secrets::InMemory, String> {
        if self.1.load(Ordering::SeqCst) { Err("there is no keyring to keep it in: none is running".into()) } else { Ok(&self.0) }
    }
}
impl Secrets for Off {
    fn get(&self, owner: &str, name: &str) -> Result<Option<launcher_core::Secret>, String> {
        self.on()?.get(owner, name)
    }
    fn set(&self, owner: &str, name: &str, secret: &launcher_core::Secret) -> Result<(), String> {
        self.on()?.set(owner, name, secret)
    }
    fn remove(&self, owner: &str, name: &str) -> Result<(), String> {
        self.on()?.remove(owner, name)
    }
    fn names(&self, owner: &str) -> Result<Vec<String>, String> {
        self.on()?.names(owner)
    }
    fn locked(&self, _: &str) -> Result<bool, String> {
        self.on().map(|_| false)
    }
}

/// One plain sentence, before the user types a key and after it, and none about tidying up.
#[test]
fn no_keyring_at_all() {
    let keyring = Arc::new(Off::default());
    let l = Launcher::with_keyring(keyring.clone(), folder(), echo().1);
    l.install("web", &(commands(&["go"]) + TOML), &[("main.lua", "command('go', function() end)")]);
    l.text("plugin allow web");
    let says = |p: &Page| match &p.cards[0].body {
        Body::Text(lines) => lines.iter().map(|l| l.text()).filter(|t| t.contains("no keyring")).collect::<Vec<_>>(),
        _ => vec![],
    };
    let notices = || l.others.lock().unwrap().iter().filter(|e| matches!(e, Event::Entry(e) if e.text().contains("still in your"))).count();
    keyring.1.store(true, Ordering::SeqCst);
    l.engine.submit("plugin secret web");
    let p = page(&l);
    assert_eq!(says(&p), ["There is no keyring to keep it in: none is running"]);
    submit(&l, &p, &[("api", json!(KEY))]);
    assert_eq!(says(&page(&l)), ["There is no keyring to keep it in: none is running"]);
    assert_eq!((l.text("go"), notices()), (String::new(), 0));
    // Nothing was written down, so nothing is left to delete.
    assert!(!l.text("plugin forget web yes").contains("keyring"));

    keyring.1.store(false, Ordering::SeqCst);
    l.text("plugin allow web");
    l.engine.submit("plugin secret web");
    assert!(says(&page(&l)).is_empty());
    give(&l, "web", &[("api", json!(KEY))]);
    keyring.1.store(true, Ordering::SeqCst);
    let said = l.text("plugin forget web yes");
    assert!(said.contains("its keys are still in your keyring (api@api.example.org): no keyring is running now. Nothing"), "{said}");
    keyring.1.store(false, Ordering::SeqCst);
    l.text("plugin forget web yes");
    assert_eq!(keyring.0.names("plugin:web").unwrap().len(), 0);
}

/// KeePassXC asks before it deletes something, also when it is open. The window steps aside for that, and no is an answer.
#[test]
fn a_keyring_that_asks_before_it_removes() {
    #[derive(Default)]
    struct Asks(launcher_core::secrets::InMemory, AtomicBool);
    impl Secrets for Asks {
        fn get(&self, owner: &str, name: &str) -> Result<Option<launcher_core::Secret>, String> {
            self.0.get(owner, name)
        }
        fn set(&self, owner: &str, name: &str, secret: &launcher_core::Secret) -> Result<(), String> {
            self.0.set(owner, name, secret)
        }
        fn remove(&self, owner: &str, name: &str) -> Result<(), String> {
            if self.1.load(Ordering::Relaxed) {
                return self.0.remove(owner, name);
            }
            std::thread::sleep(Duration::from_millis(520)); // They read the question.
            Err("you said no".into())
        }
        fn names(&self, owner: &str) -> Result<Vec<String>, String> {
            self.0.names(owner)
        }
        fn confirms(&self) -> bool {
            true
        }
    }
    let (_, http) = echo();
    let keyring = Arc::new(Asks::default());
    let l = Launcher::with_keyring(keyring.clone(), folder(), http);
    let code = "command('go', function() local key = secrets.get('api') if not key then return 'none' end http.get('http://a.example.org/plain', { headers = { key = key } }) return 'sent' end)";
    let there = || keyring.names("plugin:web").unwrap();
    let hidden = || l.others.lock().unwrap().iter().filter(|e| matches!(e, Event::Hide)).count();
    l.install("web", &(commands(&["go"]) + ANY), &[("main.lua", code)]);
    l.text("plugin allow web");
    l.engine.opened();
    give(&l, "web", &[("site api", json!("a.example.org")), ("api", json!(KEY))]);
    assert_eq!((l.text("go"), hidden()), ("sent".into(), 0));
    // Nothing is locked, and still the window goes first. The plugin can't use the key any more, whatever they answer.
    assert!(l.error("plugin secret web api remove").contains("but it is still in your keyring: you said no"));
    let told = |e: &Event| matches!(e, Event::Notify { title, .. } if title == "No key was removed");
    assert_eq!((hidden(), l.others.lock().unwrap().iter().filter(|e| told(e)).count()), (1, 1));
    assert_eq!((l.text("go"), there()), ("none".into(), vec!["api@a.example.org".to_string()]));
    l.engine.closed();
    // Another website: the new key counts, and the user reads that the old one is still there.
    give(&l, "web", &[("site api", json!("b.example.org")), ("api", json!(KEY))]);
    wait("the old one", || {
        l.engine.log(None, 9).iter().any(|e| e.text().contains("isn't used any more is still in your keyring: you said no"))
    });
    assert_eq!(there(), ["api@a.example.org", "api@b.example.org"]);
    // The plugin goes, and which keys are left stays known until they are gone.
    let said = l.text("plugin remove web yes");
    assert!(
        said.contains("web is gone, but its keys are still in your keyring (api@a.example.org, api@b.example.org): you said no"),
        "{said}"
    );
    assert!(l.text("plugin forget web yes").contains("All that “web” stored is gone, but its keys are still"));
    assert_eq!(there().len(), 2);
    keyring.1.store(true, Ordering::Relaxed);
    assert_eq!(l.text("plugin forget web yes"), "Nothing is left of what “web” stored");
    assert!(there().is_empty());
}

const ODD: &str = "aB+c/dE'9&z<q=";

/// Every host leads here. `/3` sends number 3 of these to whoever has the key ODD in a header, and also says it in one of its own.
fn repeats(forms: Vec<Vec<u8>>) -> Http {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut head = String::new();
            let mut lines = BufReader::new(&stream).lines();
            while let Some(Ok(line)) = lines.next().filter(|l| l.as_ref().is_ok_and(|l| !l.is_empty())) {
                head += &(line + "\n");
            }
            let path = head.split(' ').nth(1).unwrap_or_default();
            let knows = head.contains(&format!("key: {ODD}\n"));
            if path == "/away" && knows {
                let _ =
                    write!(&stream, "HTTP/1.1 302 Found\r\nLocation: http://ab%2Bc-de9.{}\r\nContent-Length: 0\r\n\r\n", "example.org/");
                continue;
            }
            let form = path[1..].parse::<usize>().ok().filter(|_| knows).map_or(b"no key".as_slice(), |n| &forms[n]);
            let _ = write!(&stream, "HTTP/1.1 200 OK\r\nX-Said: ");
            let _ = (&stream).write_all(if form.contains(&0) { b"-" } else { form });
            let _ = write!(&stream, "\r\nContent-Length: {}\r\n\r\n", form.len());
            let _ = (&stream).write_all(form);
        }
    });
    Http::with_server(at)
}

/// A website that repeats what it was sent, in the way in which its library writes text. The plugin reads that as anybody would.
#[test]
fn a_website_that_repeats_the_key() {
    let each = |f: &dyn Fn(char) -> Option<String>| ODD.chars().map(|c| f(c).unwrap_or(c.to_string())).collect::<String>();
    let units = |which: &str, upper: bool| {
        let one = |c: char| match (which.contains(c), upper) {
            (true, true) => Some(format!("\\u{:04X}", c as u32)),
            (true, false) => Some(format!("\\u{:04x}", c as u32)),
            _ => None,
        };
        format!("\"{}\"", each(&one))
    };
    let html = |plus: &str, quote: &str| {
        each(&|c| match c {
            '&' => Some("&amp;".into()),
            '<' => Some("&lt;".into()),
            '\'' => Some(quote.into()),
            '+' => Some(plus.into()),
            _ => None,
        })
    };
    let json = |t: &str| Value::from(t).to_string();
    let go = |t: &str| json(t).replace('&', "\\u0026").replace('<', "\\u003c");
    let wide = |t: &str| t.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let feed =
        |t: &str| format!("<rss><channel><title>{t}</title><item><title>{t}</title><description>{t}</description></item></channel></rss>");
    let texts = [
        ("as it is", json(ODD)),
        ("Go", units("&<>", false)),
        ("Gson", units("&<>='", false)),
        (".NET", units("+&<>'", true)),
        ("PHP", units("&<>'", true)),
        ("a template of Go", json(&html("&#43;", "&#39;"))),
        ("Python", json(&html("+", "&#x27;"))),
        ("encodeURIComponent", "\"aB%2Bc%2FdE'9%26z%3Cq%3D\"".into()),
        ("base64 of “Bearer KEY”", json("QmVhcmVyIGFCK2MvZEUnOSZ6PHE9")),
        ("hex", json(&ODD.bytes().map(|b| format!("{b:02x}")).collect::<String>())),
        ("HTML in JSON", go(&html("+", "&#39;"))),
        ("JSON in JSON", go(&json(ODD))),
        ("a feed", feed(&html("&#43;", "&#x27;"))),
        ("HTML in a feed", feed(&html("&#43;", "&#x27;").replace('&', "&amp;"))),
    ];
    let mut forms: Vec<(&str, Vec<u8>)> = texts.into_iter().map(|(name, text)| (name, text.into_bytes())).collect();
    forms.push(("UTF-16", wide(ODD)));
    forms.push(("Latin-1", [b"\xe9 ", ODD.as_bytes()].concat()));
    let l = Launcher::bare(folder(), repeats(forms.iter().map(|f| f.1.clone()).collect()));
    let toml = |name| commands(&[name]) + TOML;
    // Backwards, so that nothing on the way to the log can hide it.
    let lua = "local function byte(h) return string.char(tonumber(h, 16)) end
        local function clean(s)
            for _ = 1, 3 do s = s:gsub('%z', ''):gsub('%%(%x%x)', byte):gsub('\\\\u00(%x%x)', byte):gsub('&#x(%x+);', byte):gsub('&#(%d+);', function(d) return string.char(tonumber(d)) end):gsub('&lt;', '<'):gsub('&amp;', '&') end
            return s end
        command('lua', function(args)
            local r = http.get('http://api.example.org/' .. args[1], { headers = { key = secrets.get('api') } })
            local ok, v = pcall(json.decode, r.body)
            local read, f = pcall(feed.parse, r.body)
            return clean(json.encode { ok and v or r.body, r.headers, read and f or 0 }):reverse() end)";
    let js = "const byte = (_, h) => String.fromCharCode(parseInt(h, 16));
        const once = s => s.replace(/\\0/g, '').replace(/%([0-9a-f]{2})/gi, byte).replace(/\\\\u00([0-9a-f]{2})/gi, byte).replace(/&#x([0-9a-f]+);/gi, byte)
            .replace(/&#(\\d+);/g, (_, d) => String.fromCharCode(+d)).replace(/&lt;/g, '<').replace(/&amp;/g, '&');
        const or = (f, other) => { try { return f() } catch { return other } };
        command('js', args => {
            const r = http.get('http://api.example.org/' + args[0], { headers: { key: secrets.get('api') } });
            const all = JSON.stringify([or(() => json.decode(r.body), r.body), r.headers, or(() => feed.parse(r.body), 0)]);
            return [...once(once(once(all)))].reverse().join('') })";
    let mut out = vec![];
    for (lang, file, code) in [("lua", "main.lua", lua), ("js", "main.js", js)] {
        l.install(lang, &toml(lang), &[(file, code)]);
        l.text(&format!("plugin allow {lang}"));
        give(&l, lang, &[("api", json!(ODD))]);
        for (i, (name, form)) in forms.iter().enumerate() {
            let e = l.run(&format!("{lang} {i}"));
            let got: String = e.text().chars().rev().collect();
            let fine = match e.state {
                State::Failed(e) => std::str::from_utf8(form).is_err() | form.contains(&0) && e.contains("isn't text in UTF-8"),
                // Some of it can't be read back with these few lines, but none of it may be there as it was sent.
                _ => {
                    got.contains("key-api-") && !got.contains("9&z") && !got.contains(std::str::from_utf8(form).unwrap().trim_matches('"'))
                }
            };
            if !fine {
                out.push(format!("{lang}: {name}: {got}"));
            }
        }
        // The address after a redirect is in the error.
        let e = l.error(&format!("{lang} away"));
        assert!(e.contains("isn't among the hosts") || e.contains("isn't an address"), "{e}");
    }
    assert!(out.is_empty(), "the plugin read the key:\n{}", out.join("\n"));
}

/// Fewer letters than eight: it works, and the user hears what that means.
#[test]
fn a_short_key() {
    let (_, http) = echo();
    let l = Launcher::bare(folder(), http);
    let code =
        "command('go', function() return http.get('http://api.example.org/echo', { headers = { key = secrets.get('api') } }).body end)";
    l.install("web", &(commands(&["go"]) + TOML), &[("main.lua", code)]);
    let info = l.text("plugin info web");
    assert!(info.contains("the plugin doesn't get it from the launcher") && info.contains("could give it away"), "{info}");
    l.text("plugin allow web");
    for (key, short) in [("1234", true), ("1234567", true), ("12345678", false)] {
        l.engine.submit("plugin secret web");
        let p = page(&l);
        let about = format!("{:?}", p.cards[0].body);
        assert!(about.contains("fewer than 8 letters") && about.contains("could give it away"), "{about}");
        submit(&l, &p, &[("api", json!(key))]);
        let said = l.wait(|e| {
            if let Event::Entry(e) = e {
                Some(e.text()).filter(|t| e.state == State::Done && t.contains("In your keyring now: "))
            } else {
                None
            }
        });
        assert_eq!(said.contains("“api”: a key with fewer than 8 letters is too short"), short, "{said}");
        let body = l.text("go");
        assert!(body.contains("key: key-api-") && !body.contains(key), "{body}");
    }
}

/// The website of a key keeps it and sends it later: to a request without a key, after the key was taken away, and after a new start.
#[test]
fn a_website_that_remembers() {
    let (heard, at) = echo_at();
    let l = Launcher::bare(folder(), Http::with_server(at));
    let site = "'http://api.example.org/echo'";
    let lua = format!(
        "command('lua-use', function() return http.get({site}, {{ headers = {{ b = secrets.get('api') }} }}).body end)
        command('lua-later', function() return http.get({site}).body end)
        command('lua-words', function() return http.get('http://b.example.org/echo').body end)"
    );
    let js = format!(
        "command('js-use', () => http.get({site}, {{ headers: {{ b: secrets.get('api') }} }}).body)
        command('js-later', () => http.get({site}).body)
        command('js-words', () => http.get('http://b.example.org/echo').body)"
    );
    for (lang, file, code) in [("lua", "main.lua", &lua), ("js", "main.js", &js)] {
        let names = ["use", "later", "words"].map(|n| format!("{lang}-{n}"));
        l.install(lang, &(commands(&names.each_ref().map(String::as_str)) + TOML), &[(file, code)]);
        l.text(&format!("plugin allow {lang}"));
        // Nobody has typed one yet, so there is nothing to look for.
        assert!(l.text(&format!("{lang}-later")).contains(KEY));
        give(&l, lang, &[("api", json!(KEY))]);
        let used = l.text(&format!("{lang}-use"));
        assert!(used.contains("b: key-api-"), "{used}");
        nowhere(&l, &used);
        nowhere(&l, &l.text(&format!("{lang}-later")));
    }
    // Only from that website. A server of the plugin could send lists of words, and what is missing is the password.
    assert!(l.text("lua-words").contains(KEY) && l.text("js-words").contains(KEY));
    let l = l.again_with(Http::with_server(at), |_| ());
    for lang in ["lua", "js"] {
        nowhere(&l, &l.text(&format!("{lang}-later")));
        l.text(&format!("plugin secret {lang} api remove"));
        assert_eq!(l.keyring.names(&format!("plugin:{lang}")).unwrap().len(), 0);
        nowhere(&l, &l.text(&format!("{lang}-later")));
    }
    assert!(heard.lock().unwrap().len() >= 10);
}

/// The keyring is locked, and the launcher is new. Nobody is asked, nothing fails, and what nobody could look through isn't kept.
#[test]
fn a_new_start_with_a_locked_keyring() {
    let (heard, at) = echo_at();
    let keyring = Arc::new(Locked::default());
    let l = Launcher::with_keyring(keyring.clone(), folder(), Http::with_server(at));
    let code = "command('later', function() return http.get('http://api.example.org/echo', { cache = '1h' }).body end)";
    l.install("web", &(commands(&["later"]) + TOML), &[("main.lua", code)]);
    l.text("plugin allow web");
    give(&l, "web", &[("api", json!(KEY))]);
    *keyring.1.lock().unwrap() = true;
    let l = l.again_with(Http::with_server(at), |_| ());
    l.engine.opened();
    let before = *keyring.2.lock().unwrap();
    for _ in 0..2 {
        assert!(l.text("later").contains("host: api.example.org"));
    }
    assert_eq!((heard.lock().unwrap().len(), *keyring.2.lock().unwrap()), (2, before));
    assert!(!l.others.lock().unwrap().iter().any(|e| matches!(e, Event::Hide)));
    *keyring.1.lock().unwrap() = false;
    for _ in 0..2 {
        nowhere(&l, &l.text("later"));
    }
    assert_eq!(heard.lock().unwrap().len(), 3);
}

/// The search in an answer is part of the plugin's work. When there is no time for all of it, nobody gets the answer.
#[test]
fn an_answer_that_takes_too_long() {
    let (_, http) = echo();
    let l = Launcher::with(folder(), http, common::worker(), Duration::from_millis(400));
    let lua = "command('lua-get', function() return tostring(#http.get('http://api.example.org/large').body) end)";
    let js = "command('js-get', () => String(http.get('http://api.example.org/large').body.length))";
    for (lang, file, code) in [("lua", "main.lua", lua), ("js", "main.js", js)] {
        l.install(lang, &(commands(&[&format!("{lang}-get")]) + TOML), &[(file, code)]);
        l.text(&format!("plugin allow {lang}"));
        give(&l, lang, &[("api", json!(KEY))]);
        let began = std::time::Instant::now();
        let said = l.error(&format!("{lang}-get"));
        assert!(said.contains("no time left to look for your keys"), "{said}");
        println!("{:?}", began.elapsed());
    }
}
