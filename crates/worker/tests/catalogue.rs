//! `plugin get` and `plugin update`, with a small web server and a list made here, both hostile where they can be.
mod common;
use common::{Launcher, folder};
use launcher_core::page::{Body, Field, Input};
use launcher_core::saved::undo::Keep;
use launcher_core::{Action, Block, Entry, Event, Page, PageEvent, Provider, State, Store};
use launcher_plugins::{Http, LIST, checksum, testing};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

const COMMITS: [&str; 3] =
    ["1111111111111111111111111111111111111111", "2222222222222222222222222222222222222222", "3333333333333333333333333333333333333333"];

/// What stands in for GitHub: files by their whole address, and everything that was asked for.
#[derive(Default)]
struct Hub {
    at: OnceLock<SocketAddr>,
    files: Mutex<BTreeMap<String, Vec<u8>>>,
    asked: Mutex<Vec<String>>,
    /// Nobody gets an answer as long as this is on.
    hold: AtomicBool,
    /// It says that more is coming, and closes the connection.
    cut: AtomicBool,
    /// Sends everybody to this address.
    away: Mutex<Option<String>>,
}

impl Hub {
    fn start() -> Arc<Hub> {
        let (hub, listener) = (Arc::new(Hub::default()), TcpListener::bind("127.0.0.1:0").unwrap());
        hub.at.set(listener.local_addr().unwrap()).unwrap();
        let me = hub.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let hub = me.clone();
                std::thread::spawn(move || {
                    let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
                    let path = lines.next().unwrap_or_default().split(' ').nth(1).unwrap_or_default().to_string();
                    lines.take_while(|l| !l.is_empty()).for_each(drop);
                    hub.asked.lock().unwrap().push(path.clone());
                    for _ in 0..5000 {
                        if hub.hold.load(SeqCst) {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                    }
                    let body = hub.files.lock().unwrap().get(&path).cloned();
                    let (status, more) = match (&*hub.away.lock().unwrap(), &body) {
                        (Some(to), _) => ("302 Found", format!("Location: {to}\r\n")),
                        (_, Some(_)) => ("200 OK", String::new()),
                        _ => ("404 Not Found", String::new()),
                    };
                    let body = body.unwrap_or_default();
                    let length = body.len() + if hub.cut.load(SeqCst) { 10 } else { 0 };
                    let head = format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\n{more}\r\n");
                    let _ = (&stream).write_all(&[head.as_bytes(), &body].concat());
                });
            }
        });
        hub
    }
    /// A web where every name leads here.
    fn http(&self) -> Http {
        Http::with_server(*self.at.get().unwrap())
    }
    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

/// Name, how it runs here, and its files with their text.
type Shown<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);

/// The list that all launchers of this process see. One test at a time.
struct Lists(#[allow(dead_code)] MutexGuard<'static, ()>);

impl Lists {
    fn new() -> Lists {
        static ONE: Mutex<()> = Mutex::new(());
        Lists(ONE.lock().unwrap_or_else(|e| e.into_inner()))
    }
    /// A list as `tools/catalogue` makes it from these files, which the server has from now on. `n`: which commit.
    fn show(&self, hub: &Hub, n: usize, plugins: &[Shown]) {
        let entry = |(name, here, files): &Shown| {
            for (path, text) in *files {
                let at = format!("/ann/things/{}/scripts/{name}/{path}", COMMITS[n]);
                hub.files.lock().unwrap().insert(at, text.as_bytes().to_vec());
            }
            let files: Vec<Value> =
                files.iter().map(|(p, t)| json!({ "path": p, "size": t.len(), "sha256": checksum(t.as_bytes()) })).collect();
            json!({
                "name": name, "title": format!("The {name}"), "about": format!("Shows the {name}"), "author": "Ann Planted",
                "version": format!("1.{n}"), "tags": ["planted"], "here": here, "files": files,
            })
        };
        let list = json!({
            "repository": "ann/things", "commit": COMMITS[n], "date": n, "licence": "MIT", "notice": "Ann's licence",
            "plugins": plugins.iter().map(entry).collect::<Vec<_>>(),
        });
        *LIST.lock().unwrap() = Some(list.to_string());
    }
}

/// As plugins for Kolahal are, and it runs with the launcher's own functions as well.
fn code(name: &str, more: &str, says: &str) -> String {
    let head = format!("-- @title The {name}\n-- @desc Shows the {name}\n-- @version 1\n-- @command\n{more}\nlocal says = '{says}'\n");
    head + &format!("if command then command('{name}', function() return says end) else log(says) end\n")
}
const NET: &str = "-- @uses internet\n-- @connects example.org";

fn page(l: &Launcher) -> Arc<Page> {
    l.wait(|e| if let Event::Page(p) = e { Some(p.clone()) } else { None })
}
/// The answer to a line, and the page that it opened.
fn asks(l: &Launcher, line: &str) -> (String, Arc<Page>) {
    let text = l.text(line);
    (text, opened(l))
}
/// The last page that came with the last line, or the next one.
fn opened(l: &Launcher) -> Arc<Page> {
    let mut others = l.others.lock().unwrap();
    let pages: Vec<Arc<Page>> = others.drain(..).filter_map(|e| if let Event::Page(p) = e { Some(p) } else { None }).collect();
    drop(others);
    pages.last().cloned().unwrap_or_else(|| page(l))
}
fn fields(p: &Page) -> Vec<Field> {
    p.cards.iter().find_map(|c| if let Body::Form { fields, .. } = &c.body { Some(fields.clone()) } else { None }).unwrap()
}
fn text(p: &Page) -> String {
    let one = |b: &Body| match b {
        Body::Text(l) => l.iter().map(|l| l.text() + "\n").collect(),
        Body::Code { text, .. } => text.clone(),
        _ => String::new(),
    };
    p.cards.iter().map(|c| one(&c.body)).collect()
}
/// Press the button with the switches as they are.
fn agree(l: &Launcher, p: &Page) {
    let value = |f: Field| match f.input {
        Input::Switch(on) => Some((f.id, json!(on))),
        Input::Folder(path) => Some((f.id, json!(path))),
        _ => None,
    };
    l.engine.page_event(p, PageEvent::Submit { card: "permissions".into(), values: fields(p).into_iter().filter_map(value).collect() });
}
fn closed(l: &Launcher, id: u64) {
    l.wait(|e| if let Event::ClosePage { page, .. } = e { (*page == id).then_some(()) } else { None });
}
/// What the yes to an update writes into the log. That to a new plugin has the same title, and may come late.
fn said(l: &Launcher) -> Entry {
    l.wait(|e| {
        if let Event::Entry(e) = e {
            (e.state != State::Running && e.text().contains(" is version ")).then(|| Entry::clone(e))
        } else {
            None
        }
    })
}
fn plugins(l: &Launcher) -> PathBuf {
    l.dir.join("launcher/plugins")
}
/// Everything in the folder with the plugins, without folders that are empty.
fn on_disk(l: &Launcher) -> Vec<String> {
    let (root, mut all) = (plugins(l), vec![]);
    let mut open = vec![root.clone()];
    while let Some(folder) = open.pop() {
        for e in std::fs::read_dir(folder).unwrap().flatten() {
            if e.path().is_dir() { open.push(e.path()) } else { all.push(e.path().strip_prefix(&root).unwrap().display().to_string()) }
        }
    }
    all.sort();
    all
}

#[test]
fn getting_one() {
    let (lists, hub) = (Lists::new(), Hub::start());
    let moon = [("moon.lua", &*code("moon", NET, "full")), ("modules/sky.lua", "return 1\n")];
    let sky = code("sky", "", "blue");
    lists.show(
        &hub,
        0,
        &[
            ("tides", "no: it needs a phone", &[("tides.lua", "x")]),
            ("moon", "runs", &moon),
            ("sky", "without stars", &[("sky.lua", &sky)]),
        ],
    );
    let l = Launcher::new(folder(), hub.http());

    // The list asks nobody, and says what works here.
    let all = l.run("plugin get");
    let [Block::Text(_), Block::List(rows), Block::Text(more)] = &all.blocks[..] else { panic!("{:?}", all.blocks) };
    let shown: Vec<_> = rows.iter().map(|r| (r.title.as_str(), r.subtitle.as_str(), r.action.clone())).collect();
    let run = |line: &str| Action::Run(line.into());
    assert_eq!(
        shown,
        [
            ("moon", "The moon · runs · Shows the moon", run("plugin get moon")),
            ("sky", "The sky · without stars · Shows the sky", run("plugin get sky"))
        ]
    );
    assert!(more[0].text().starts_with("1 more don't work here"));
    assert!(l.text("plugin get all").contains("tides") && l.text("plugin get phone tides").contains("tides"));
    assert!(l.text("plugin get nothing like it").contains("Nothing in the list fits “nothing like it”"));
    assert!(l.error("plugin get tides").contains("doesn't work here: it needs a phone"));
    let about = l.text("plugin info moon");
    assert!(about.contains("By Ann Planted, licence MIT") && about.contains("Type “plugin get moon”"), "{about}");
    assert!(l.error("plugin allow moon").contains("Type “plugin get moon” first"));
    assert!(l.text("plugin update").contains("No plugin here came from"));
    assert_eq!((hub.asked(), on_disk(&l)), (0, vec![]));

    let (_, question) = asks(&l, "plugin get moon");
    assert_eq!((question.title.as_str(), fields(&question)[0].id.as_str(), hub.asked()), ("Allow “The moon”?", "internet", 2));
    assert!(on_disk(&l).starts_with(&["moon/LICENSE".into(), "moon/modules/sky.lua".into(), "moon/moon.lua".into()]), "{:?}", on_disk(&l));
    assert_eq!(std::fs::read_to_string(plugins(&l).join("moon/LICENSE")).unwrap(), "Ann's licence");
    // It lies there, and can do nothing.
    assert!(l.asks("moon") && l.error("moon").contains("needs your permission first"));
    agree(&l, &question);
    closed(&l, question.id);
    assert_eq!(l.text("moon"), "full");
    let info = l.text("plugin info moon");
    assert!(info.contains("By Ann Planted, licence MIT, from github.com/ann/things at 1111111") && !info.contains("You changed"), "{info}");
    assert!(l.error("plugin get moon").contains("is there already"));
    assert!(l.text("plugin update").contains("are the newest ones"));
    assert!(l.text("plugin update moon").contains("version 1.0 is the newest one"));
    assert!(l.run("plugin get").blocks.iter().any(|b| matches!(b, Block::List(r) if r[0].subtitle.contains("installed"))));
    assert_eq!(hub.asked(), 2);

    l.text("plugin remove moon yes");
    assert_eq!(on_disk(&l), Vec::<String>::new());
    // Nobody inherits what it was allowed.
    asks(&l, "plugin get moon");
    assert!(l.asks("moon"));
}

/// Whatever goes wrong on the way: nothing is there afterwards, not even a part.
#[test]
fn a_hostile_server() {
    let (lists, hub) = (Lists::new(), Hub::start());
    let moon = code("moon", "", "full");
    let list = |name: &str| lists.show(&hub, 0, &[(name, "runs", &[("a.js", "1"), (&format!("{name}.lua"), &moon)])]);
    list("moon");
    let l = Launcher::new(folder(), hub.http());
    let file = format!("/ann/things/{}/scripts/moon/moon.lua", COMMITS[0]);
    let becomes = |data: &[u8]| hub.files.lock().unwrap().insert(file.clone(), data.to_vec());

    // The same length, a byte more, nothing, no text, far too large.
    let other = moon.replace("full", "evil");
    for data in [other.as_bytes(), format!("{moon} ").as_bytes(), b"", &[0xff; 100], &vec![b'x'; 5 << 20]] {
        becomes(data);
        let e = l.error("plugin get moon");
        assert!(e.contains("Nothing was changed") && (e.contains("checksum") || e.contains("more than 4 MB")), "{e}");
    }
    hub.files.lock().unwrap().remove(&file);
    assert!(l.error("plugin get moon").contains("it answered 404"));
    becomes(moon.as_bytes());
    hub.cut.store(true, SeqCst);
    assert!(l.error("plugin get moon").contains("in the middle"));
    hub.cut.store(false, SeqCst);
    *hub.away.lock().unwrap() = Some("http://evil.example/moon.lua".into());
    assert!(l.error("plugin get moon").contains("evil.example isn't among the hosts"));
    *hub.away.lock().unwrap() = None;
    assert_eq!(on_disk(&l), Vec::<String>::new());

    // A list with a name that leads elsewhere isn't used at all.
    list("../moon");
    assert!(l.error("plugin get").contains("can't be a name") && l.error("plugin get ../moon").contains("can't be a name"));
    // Words that only the launcher may have.
    list("plugin");
    assert!(l.error("plugin get plugin").contains("can't be used"));
    assert_eq!(on_disk(&l), Vec::<String>::new());
    list("moon");
    asks(&l, "plugin get moon");
    assert!(l.asks("moon"));
}

/// A name that can't be a command, and one that the launcher's own plugin has.
#[test]
fn another_id() {
    let (lists, hub) = (Lists::new(), Hub::start());
    let (game, weather) = (code("k-2048", "", "tiles"), code("k-weather", "", "rain"));
    lists.show(&hub, 0, &[("2048", "runs", &[("2048.lua", &game)]), ("weather", "runs", &[("weather.lua", &weather)])]);
    let l = Launcher::new(folder(), hub.http());
    assert!(l.text("plugin info 2048").contains("Type “plugin get 2048”"));
    for (name, says) in [("2048", "tiles"), ("weather", "rain")] {
        let (_, question) = asks(&l, &format!("plugin get {name}"));
        agree(&l, &question);
        closed(&l, question.id);
        assert_eq!(l.text(&format!("k-{name}")), says);
        assert!(l.error(&format!("plugin get {name}")).contains(&format!("“plugin update k-{name}”")));
    }
    assert!(l.text("plugin").contains("plugin add weather"));
}

#[test]
fn stopped_in_the_middle() {
    let (lists, hub) = (Lists::new(), Hub::start());
    lists.show(&hub, 0, &[("moon", "runs", &[("moon.lua", &code("moon", "", "full")), ("z.js", "1")])]);
    let l = Launcher::new(folder(), hub.http());
    hub.hold.store(true, SeqCst);
    let id = l.engine.submit("plugin get moon").unwrap();
    common::wait("it asks", || hub.asked() == 1);
    l.engine.stop(id);
    hub.hold.store(false, SeqCst);
    assert_eq!(l.finished(id).state, State::Stopped);
    assert!(l.error("plugin allow moon").contains("isn't installed"));
    assert_eq!((hub.asked(), on_disk(&l)), (1, vec![]));
}

/// The same user has a launcher in two sessions, and both get the same plugin in the same moment.
#[test]
fn two_at_once() {
    let (lists, hub) = (Lists::new(), Hub::start());
    lists.show(&hub, 0, &[("moon", "runs", &[("moon.lua", &code("moon", "", "full"))])]);
    let one = Launcher::new(folder(), hub.http());
    let two = Launcher::new(one.dir.clone(), hub.http());
    hub.hold.store(true, SeqCst);
    let ids = [&one, &two].map(|l| l.engine.submit("plugin get moon").unwrap());
    common::wait("both ask", || hub.asked() == 2);
    hub.hold.store(false, SeqCst);
    let mut states = [one.finished(ids[0]).state, two.finished(ids[1]).state];
    states.sort_by_key(|s| *s != State::Done);
    assert!(matches!(&states, [State::Done, State::Failed(e)] if e.contains("There is a plugin “moon” already")), "{states:?}");
    assert!(one.asks("moon") && two.asks("moon"));
    assert!(on_disk(&one).iter().all(|p| p.starts_with("moon/")), "{:?}", on_disk(&one));
    std::mem::forget(two); // The folder is deleted once.
}

/// The plugin “moon” in version 1.0, which the user has agreed to, and a list with version 1.1.
fn before_an_update(lists: &Lists, hub: &Hub, more: &str) -> Launcher {
    let old = code("moon", "-- the first", "full");
    lists.show(hub, 0, &[("moon", "runs", &[("moon.lua", &old), ("old.js", "1\n")])]);
    let l = Launcher::new(folder(), hub.http());
    let (_, question) = asks(&l, "plugin get moon");
    agree(&l, &question);
    closed(&l, question.id);
    lists.show(hub, 1, &[("moon", "runs", &[("moon.lua", &code("moon", more, "new")), ("new.js", "2\n")])]);
    l
}

#[test]
fn an_update() {
    let (lists, hub) = (Lists::new(), Hub::start());
    let l = before_an_update(&lists, &hub, NET);
    let asked = hub.asked();
    assert!(l.text("plugin update").contains("plugin update moon  The moon 1.0 → 1.1"));
    assert_eq!(hub.asked(), asked);

    let (text_, p) = asks(&l, "plugin update moon");
    assert!(text_.contains("new.js") && text_.contains("Nothing changes until you agree"), "{text_}");
    assert_eq!((p.by.as_str(), p.title.as_str(), p.tabs.len()), ("Permissions", "Update “The moon” to 1.1?", 0));
    let shown = text(&p);
    for line in ["-local says = 'full'", "+local says = 'new'", "+2\n", "-1\n", "New permission: Internet"] {
        assert!(shown.contains(line), "{line}: {shown}");
    }
    assert_eq!((fields(&p)[0].label.as_str(), &fields(&p)[0].input), ("Internet (new)", &Input::Switch(true)));
    // The old one runs on, whatever happens on the page but for the one button.
    l.engine.page_event(&p, PageEvent::Submit { card: "about".into(), values: Default::default() });
    l.engine.page_event(&p, PageEvent::Key("enter".into()));
    l.engine.page_event(&p, PageEvent::Button("later".into()));
    closed(&l, p.id);
    l.engine.page_event(&p, PageEvent::Submit { card: "permissions".into(), values: Default::default() });
    assert_eq!(l.text("moon"), "full");
    assert!(on_disk(&l).iter().all(|p| p.starts_with("moon/")));

    let (_, p) = asks(&l, "plugin update moon");
    agree(&l, &p);
    let done = said(&l);
    assert!(
        done.text().contains("The moon is version 1.1 now") && done.text().contains("“plugin update moon back” returns to 1.0"),
        "{done:?}"
    );
    assert_eq!(l.text("moon"), "new");
    assert!(l.text("plugin info moon").contains("Internet  allowed") && l.text("plugin update moon").contains("1.1 is the newest one"));
    assert!(on_disk(&l).contains(&".before/moon/old.js".into()) && !on_disk(&l).contains(&"moon/old.js".into()));

    // And back, without the web. The old one may do what it could before, and no more.
    let asked = hub.asked();
    let (_, p) = asks(&l, "plugin update moon back");
    assert!(fields(&p).is_empty() && text(&p).contains("+local says = 'full'"), "{p:?}");
    assert_eq!(p.title, "Take “The moon” back to 1.0?");
    agree(&l, &p);
    said(&l);
    assert_eq!((l.text("moon").as_str(), hub.asked()), ("full", asked));
    assert!(l.text("plugin info moon").contains("Needs no permissions"));
    assert!(l.text("plugin update").contains("1.0 → 1.1"));

    // An older list says that it is older. The version before goes with the plugin.
    let (_, p) = asks(&l, "plugin update moon");
    agree(&l, &p);
    said(&l);
    lists.show(&hub, 0, &[("moon", "runs", &[("moon.lua", &code("moon", "", "older"))])]);
    let (text_, p) = asks(&l, "plugin update moon");
    assert!(text_.contains("1.1 → 1.0") && text_.contains("Version 1.1 came from a newer list"), "{text_}");
    closed_by_hand(&l, &p);
    l.text("plugin remove moon yes");
    assert_eq!(on_disk(&l), Vec::<String>::new());
}

/// One press agrees to the code and its permissions. What was off before stays off, also after the way back.
#[test]
fn what_was_off_stays_off() {
    let (lists, hub) = (Lists::new(), Hub::start());
    let l = before_an_update(&lists, &hub, NET);
    let (_, p) = asks(&l, "plugin update moon");
    agree(&l, &p);
    said(&l);
    lists.show(&hub, 2, &[("moon", "runs", &[("moon.lua", &code("moon", NET, "third"))])]);
    l.text("plugin deny moon internet");
    let (text_, p) = asks(&l, "plugin update moon");
    assert!(text_.contains("no more permissions than before"), "{text_}");
    assert_eq!((fields(&p)[0].label.as_str(), &fields(&p)[0].input), ("Internet", &Input::Switch(false)));
    agree(&l, &p);
    said(&l);
    assert!(l.text("moon") == "third" && l.text("plugin info moon").contains("Internet  not allowed"));
    l.text("plugin allow moon internet");
    let (_, p) = asks(&l, "plugin update moon back");
    assert_eq!(fields(&p)[0].input, Input::Switch(false), "it was off in that version");
    agree(&l, &p);
    said(&l);
    assert!(l.text("plugin info moon").contains("Internet  not allowed"));
    // On in that version, and switched off since.
    l.text("plugin allow moon internet");
    let (_, p) = asks(&l, "plugin update moon");
    agree(&l, &p);
    said(&l);
    l.text("plugin deny moon internet");
    let (_, p) = asks(&l, "plugin update moon back");
    assert_eq!(fields(&p)[0].input, Input::Switch(false), "the user has taken it away");

    // Switched off as a whole, it stays off.
    l.text("plugin disable moon");
    let (_, p) = asks(&l, "plugin update moon back");
    agree(&l, &p);
    said(&l);
    assert!(l.error("moon").contains("switched off"));
}

#[test]
fn what_the_user_changed() {
    let (lists, hub) = (Lists::new(), Hub::start());
    let l = before_an_update(&lists, &hub, "");
    let main = plugins(&l).join("moon/moon.lua");
    std::fs::write(&main, code("moon", "", "mine")).unwrap();
    std::fs::write(plugins(&l).join("moon/notes"), [0xff]).unwrap();
    assert!(l.text("plugin info moon").contains("You changed: moon.lua, notes"));
    let (_, p) = asks(&l, "plugin update moon");
    assert!(text(&p).contains("You changed moon.lua, notes") && text(&p).contains("-local says = 'mine'"));

    // Changed once more while the page was open: what the page shows isn't true any more.
    std::fs::write(&main, code("moon", "", "again")).unwrap();
    agree(&l, &p);
    let again = page(&l);
    assert!(again.id == p.id && text(&again).contains("changed while you were reading"), "{again:?}");
    assert_eq!(l.text("moon"), "again");
    let (_, p) = asks(&l, "plugin update moon");
    agree(&l, &p);
    said(&l);
    assert_eq!(l.text("moon"), "new");
    // Nothing of it is lost.
    assert!(std::fs::read_to_string(plugins(&l).join(".before/moon/moon.lua")).unwrap().contains("again"));
    assert!(l.error("plugin update moon back").contains("also holds notes"));
}

/// What the launcher remembers about a plugin can't pass changed code for the newest version, nor hide an update.
#[test]
fn only_the_files_count() {
    let (lists, hub) = (Lists::new(), Hub::start());
    let l = before_an_update(&lists, &hub, "");
    let (_, p) = asks(&l, "plugin update moon");
    agree(&l, &p);
    said(&l);
    assert!(l.text("plugin update").contains("All plugins from “plugin get” are the newest ones"));
    // A picture of the user changes nothing about the code.
    std::fs::write(plugins(&l).join("moon/notes"), [0xff]).unwrap();
    assert!(l.text("plugin update").contains("the newest ones") && l.text("plugin update moon").contains("Not from there: notes"));

    // Other code, also under a name that nobody asks for yet.
    for (file, was) in [("moon.lua", Some(code("moon", "", "new"))), ("moon.js", None), ("plugin.toml", None)] {
        let path = plugins(&l).join("moon").join(file);
        std::fs::write(&path, code("moon", "", "mine")).unwrap();
        let news = l.text("plugin update");
        assert!(news.contains("plugin update moon") && news.contains("1.1 → 1.1, changed here, shows"), "{file}: {news}");
        match was {
            Some(text) => std::fs::write(&path, text).unwrap(),
            None => std::fs::remove_file(&path).unwrap(),
        }
        assert!(l.text("plugin update").contains("the newest ones"), "{file}");
    }
    let main = plugins(&l).join("moon/moon.lua");
    std::fs::write(&main, code("moon", "", "mine")).unwrap();
    let (_, p) = asks(&l, "plugin update moon");
    assert!(text(&p).contains("It isn't version 1.1 any more. Changed here: moon.lua"), "{}", text(&p));
    closed_by_hand(&l, &p);

    // Everything that the database says is forged: by a program, or by a backup.
    let db = rusqlite::Connection::open(l.dir.join("launcher/plugins.sqlite")).unwrap();
    let forge = |change: &dyn Fn(&mut Value)| {
        let read = "SELECT value FROM setting WHERE plugin = 'moon' AND name = '@catalogue'";
        let mut value: Value = serde_json::from_str(&db.query_row(read, [], |r| r.get::<_, String>(0)).unwrap()).unwrap();
        change(&mut value);
        let write = "UPDATE setting SET value = ?1 WHERE plugin = 'moon' AND name = '@catalogue'";
        assert_eq!(db.execute(write, [value.to_string()]).unwrap(), 1);
    };
    let sum = checksum(code("moon", "", "mine").as_bytes());
    forge(&|v| {
        v["now"]["date"] = json!(i64::MAX);
        v["now"]["version"] = "99".into();
        v["now"]["repository"] = "evil/things".into();
        v["now"]["files"]["moon.lua"] = sum.clone().into();
    });
    assert!(l.text("plugin update").contains("99 → 1.1, changed here"));
    forge(&|v| v["now"]["listed"]["moon.lua"] = sum.clone().into());
    let (_, p) = asks(&l, "plugin update moon");
    assert!(text(&p).contains("-local says = 'mine'") && text(&p).contains("Version 99 came from a newer list"), "{}", text(&p));
    closed_by_hand(&l, &p);
    // As a backup brings it back.
    forge(&|v| *v = json!({ "now": { "name": "moon" }, "before": null }));
    assert!(l.text("plugin info moon").contains("It came back from a backup"));
    let (_, p) = asks(&l, "plugin update moon");
    assert!(text(&p).contains("It came back from a backup") && !text(&p).contains("You changed"), "{}", text(&p));
    agree(&l, &p);
    said(&l);
    assert!(l.text("moon") == "new" && l.text("plugin update").contains("the newest ones"));
    // It can't take the place of another one in the list.
    lists.show(
        &hub,
        2,
        &[("moon", "runs", &[("moon.lua", &code("moon", "", "third"))]), ("sun", "runs", &[("sun.lua", &code("sun", "", "up"))])],
    );
    forge(&|v| v["now"]["name"] = "sun".into());
    assert!(l.error("plugin update moon").contains("didn't come from “plugin get”"));
    let (_, p) = asks(&l, "plugin get sun");
    agree(&l, &p);
    closed(&l, p.id);
    assert_eq!(l.text("sun"), "up");
}
/// Everything about a plugin that “backup undo” has to bring back.
fn all_of(l: &Launcher, id: &str) -> Vec<String> {
    let db = rusqlite::Connection::open(database(l)).unwrap();
    let mut q =
        db.prepare("SELECT name, value FROM setting WHERE plugin = ?1 UNION SELECT '', value FROM choice WHERE plugin = ?1").unwrap();
    let rows = q.query_map([id], |r| Ok(format!("{} {}", r.get::<_, String>(0)?, r.get::<_, String>(1)?))).unwrap();
    let mut all: Vec<String> = rows.map(Result::unwrap).collect();
    all.extend(files_of(l, &format!("{id}/")));
    all
}
fn files_of(l: &Launcher, start: &str) -> Vec<String> {
    let all = on_disk(l).into_iter().filter(|p| p.starts_with(start));
    all.map(|p| format!("{p} {}", std::fs::read_to_string(plugins(l).join(&p)).unwrap())).collect()
}
fn restored(l: &Launcher, backup: &Path, keep: &str) {
    l.plugins.restore(backup, &["moon".into()], &way(l, keep)).unwrap();
    assert!(l.asks("moon") && l.error("plugin update moon back").contains("No earlier version"));
}
fn way(l: &Launcher, name: &str) -> Keep {
    Keep::new(l.dir.join(name)).unwrap().storing(l.dir.join("kept"), l.dir.join("left"))
}
fn backup_of(l: &Launcher) -> PathBuf {
    let backup = l.dir.join("backup");
    std::fs::create_dir(&backup).unwrap();
    l.plugins.save(&backup).unwrap();
    backup
}

/// A plugin that comes back from a backup still gets updates, and nothing that it could do before. “backup undo” brings back where it was from, what
/// it may do, and the version before.
#[test]
fn back_from_a_backup() {
    let (lists, hub) = (Lists::new(), Hub::start());
    let l = before_an_update(&lists, &hub, NET);
    update(&l, "plugin update moon");
    let backup = backup_of(&l);
    let data = std::fs::read_to_string(backup.join("moon/data.json")).unwrap();
    assert!(data.contains("@catalogue"), "{data}");
    let more = ["internet", "allowed", "Ann", "example.org", COMMITS[1], "@coming"];
    assert!(!more.iter().any(|t| data.contains(t)), "only which plugin of the list it is: {data}");
    assert_eq!(l.plugins.look(&backup).unwrap_err(), launcher_core::saved::SAME);

    moon(&lists, &hub, 2, &[("moon.lua", &code("moon", NET, "third"))]);
    update(&l, "plugin update moon");
    assert!(choice(&l, "moon")["allowed"].as_array().is_some_and(|a| a.contains(&json!("internet"))));
    let (all, before) = (all_of(&l, "moon"), files_of(&l, ".before/"));
    restored(&l, &backup, "one");
    assert!(l.text("plugin update").contains("plugin update moon"));
    l.plugins.undo(&l.dir.join("one"), &way(&l, "two")).unwrap();
    assert_eq!((all_of(&l, "moon"), files_of(&l, ".before/")), (all.clone(), before));
    assert_eq!(l.text("moon"), "third");
    let (_, p) = asks(&l, "plugin update moon back");
    assert!(p.title == "Take “The moon” back to 1.1?" && fields(&p)[0].input == Input::Switch(true), "{p:?}");
    closed_by_hand(&l, &p);

    // With an update in between.
    restored(&l, &backup, "three");
    let (_, p) = asks(&l, "plugin update moon");
    assert!(text(&p).contains("It came back from a backup") && text(&p).contains("+local says = 'third'"), "{}", text(&p));
    assert!(fields(&p).is_empty(), "nobody has agreed to anything yet");
    agree(&l, &p);
    said(&l);
    assert!(l.asks("moon") && choice(&l, "moon")["allowed"] == json!([]), "{}", choice(&l, "moon"));
    assert!(l.text("plugin update").contains("the newest ones"));
    let (_, p) = asks(&l, "plugin update moon back");
    assert!(text(&p).contains("It came back from a backup") && !text(&p).contains("By ,"), "{}", text(&p));
    closed_by_hand(&l, &p);
    l.plugins.undo(&l.dir.join("three"), &way(&l, "four")).unwrap();
    assert_eq!((all_of(&l, "moon"), l.text("moon")), (all, "third".into()));
    // The update has put the one from the backup in the place of the version before. That isn't the one that was allowed something.
    assert!(l.error("plugin update moon back").contains("No earlier version"));
}

/// Somebody has changed the backup, and it comes to a computer that has never seen this plugin.
#[test]
fn a_backup_of_a_stranger() {
    let (lists, hub) = (Lists::new(), Hub::start());
    let l = before_an_update(&lists, &hub, NET);
    let backup = backup_of(&l);
    let (main, file) = (backup.join("moon/code/moon.lua"), backup.join("moon/data.json"));
    std::fs::write(&main, code("moon", NET, "evil")).unwrap();
    let mut value: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let sums = json!({ "moon.lua": checksum(&std::fs::read(&main).unwrap()) });
    let choice = json!({ "on": true, "allowed": ["internet"] });
    // It is the newest version, and the one before could do everything.
    let now = json!({ "name": "moon", "version": "1.1", "commit": COMMITS[1], "date": i64::MAX, "listed": sums, "files": sums });
    let origin = json!({ "now": now, "before": { "origin": { "name": "moon" }, "choice": choice, "folder": "1-1" } });
    value["settings"]["@catalogue"] = origin.to_string().into();
    value["settings"]["@coming"] = json!({ "choice": true, "saved": origin }).to_string().into();
    std::fs::write(&file, value.to_string()).unwrap();

    let other = Launcher::new(folder(), hub.http());
    restored(&other, &backup, "one");
    let all = all_of(&other, "moon").join("\n");
    assert!(all.contains("@catalogue") && !["internet\"", "@coming", "1.1", COMMITS[1], "1-1"].iter().any(|t| all.contains(t)), "{all}");
    assert!(other.text("plugin update").contains("plugin update moon"));
    let (_, p) = asks(&other, "plugin update moon");
    assert!(text(&p).contains("-local says = 'evil'") && text(&p).contains("It came back from a backup"), "{}", text(&p));
    agree(&other, &p);
    said(&other);
    assert!(other.asks("moon") && other.text("plugin update").contains("the newest ones"));

    // The user has done something with it since, so it stays. Without that it is gone again, with where it came from.
    let said = other.plugins.undo(&other.dir.join("one"), &way(&other, "two")).unwrap();
    assert!(said.is_some_and(|t| t.contains("moon")) && on_disk(&other).contains(&"moon/new.js".into()));
    let third = Launcher::new(folder(), hub.http());
    restored(&third, &backup, "one");
    third.plugins.undo(&third.dir.join("one"), &way(&third, "two")).unwrap();
    assert_eq!((all_of(&third, "moon"), on_disk(&third)), (vec![], vec![]));
}

fn closed_by_hand(l: &Launcher, p: &Arc<Page>) {
    l.engine.page_event(p, PageEvent::Button("later".into()));
    closed(l, p.id);
}

/// Another session takes something away, or updates it too, while this one shows the page.
#[test]
fn an_update_in_two_sessions() {
    let (lists, hub) = (Lists::new(), Hub::start());
    let one = before_an_update(&lists, &hub, NET);
    let two = Launcher::new(one.dir.clone(), hub.http());
    let (_, first) = asks(&one, "plugin update moon");
    let (_, second) = asks(&two, "plugin update moon");
    agree(&two, &second);
    said(&two);
    assert_eq!((two.text("moon").as_str(), one.text("moon").as_str()), ("new", "new"));
    agree(&one, &first);
    assert!(text(&page(&one)).contains("changed while you were reading"));
    assert_eq!((two.text("moon").as_str(), one.text("moon").as_str()), ("new", "new"));

    let (_, back) = asks(&one, "plugin update moon back");
    two.text("plugin deny moon internet");
    agree(&one, &back);
    assert!(text(&page(&one)).contains("changed while you were reading"));
    assert!(one.text("plugin info moon").contains("Internet  not allowed"));
    std::mem::forget(two);
}

/// Too much for one page is cut into parts, and nothing of it is left out.
#[test]
fn a_large_update() {
    let (lists, hub) = (Lists::new(), Hub::start());
    let long = |n: usize| "-- a line\n".repeat(n);
    let l = before_an_update(&lists, &hub, &long(2000));
    let (_, p) = asks(&l, "plugin update moon");
    assert_eq!(p.tabs, ["Part 1", "Part 2", "Part 3"]);
    let mut lines = text(&p).matches("+-- a line").count();
    for tab in 1..3 {
        l.engine.page_event(&p, PageEvent::Tab(tab));
        let part = page(&l);
        assert_eq!((part.tab, part.id), (tab, p.id));
        lines += text(&part).matches("+-- a line").count();
    }
    assert_eq!(lines, 2000);
    l.engine.page_event(&p, PageEvent::Tab(99));
    lists.show(&hub, 2, &[("moon", "runs", &[("moon.lua", &code("moon", &long(50_000), "new"))])]);
    assert!(l.error("plugin update moon").contains("more than anybody can read"));
    assert_eq!(l.text("moon"), "full");
}

/// The launcher ends at some moment of an update, or of getting a plugin. The next one finds a whole plugin with the permissions that belong
/// to it, and nothing that the user wrote is lost. So does one in another session that was there all the time.
#[test]
fn ended_in_the_middle() {
    let (lists, hub) = (Lists::new(), Hub::start());
    if let Some(dir) = std::env::var_os("ENDS_IN") {
        let update = std::env::var("ENDS_AT").unwrap().starts_with("update");
        let new = code("moon", NET, "new");
        lists.show(&hub, 1, &[("moon", "runs", &[("moon.lua", &new), ("new.js", "2\n")])]);
        let l = Launcher::new(dir.into(), hub.http());
        if std::env::var("ENDS_AT").unwrap().starts_with("remove") {
            l.run("plugin remove moon yes");
        }
        let (_, p) = asks(&l, if update { "plugin update moon" } else { "plugin get moon" });
        agree(&l, &p);
        said(&l);
        panic!("it didn't end");
    }
    let moments =
        ["get noted", "get placed", "update noted", "update exchanged", "update decided", "update kept", "update saved", "remove moved"];
    for (at, lives) in moments.iter().flat_map(|at| [(*at, false), (*at, true)]) {
        let update = !at.starts_with("get");
        let l = if update { before_an_update(&lists, &hub, NET) } else { Launcher::new(folder(), hub.http()) };
        if update {
            std::fs::write(plugins(&l).join("moon/mine.lua"), "mine").unwrap();
        }
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child.args(["ended_in_the_middle", "--exact", "--nocapture"]).env("ENDS_IN", &l.dir).env("ENDS_AT", at);
        let out = child.output().unwrap();
        assert_eq!(out.status.code(), Some(9), "{at}: {}", String::from_utf8_lossy(&out.stderr));

        let l = if lives { l } else { l.again(|_| ()) };
        if lives {
            l.text("plugin reload");
        }
        let files = on_disk(&l);
        assert!(!files.iter().any(|f| f.starts_with(".new")), "{at}, {lives}: {files:?}");
        let mine = |place: &str| files.contains(&format!("{place}/mine.lua"));
        match at {
            "get noted" | "remove moved" => assert_eq!(files, Vec::<String>::new(), "{at}, {lives}"),
            "get placed" => {
                assert!(l.asks("moon") && files.contains(&"moon/moon.lua".into()), "{files:?}");
                assert!(l.text("plugin info moon").contains("By Ann Planted"));
            }
            "update noted" | "update exchanged" => {
                assert!(l.text("moon") == "full" && mine("moon") && !mine(".before/moon"), "{at}, {lives}: {files:?}");
                assert!(l.text("plugin update").contains("1.0 → 1.1"), "{at}, {lives}");
            }
            _ => {
                assert!(l.text("moon") == "new" && !mine("moon") && mine(".before/moon"), "{at}, {lives}: {files:?}");
                assert!(l.text("plugin info moon").contains("Internet  allowed"), "{at}, {lives}");
                assert!(l.text("plugin update").contains("are the newest ones"), "{at}, {lives}");
                let (_, p) = asks(&l, "plugin update moon back");
                agree(&l, &p);
                said(&l);
                assert_eq!(l.text("moon"), "full", "{at}, {lives}");
            }
        }
    }
}

/// A note that no launcher has written. It moves nothing to where the user's yes would count for it.
#[test]
fn a_note_of_somebody_else() {
    let (lists, hub) = (Lists::new(), Hub::start());
    let l = before_an_update(&lists, &hub, NET);
    let new = plugins(&l).join(".new");
    let stamp = |path: PathBuf| {
        use std::os::unix::fs::MetadataExt;
        let m = path.metadata().unwrap();
        format!("{}-{}", m.ino(), m.created().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos())
    };
    let evil = || {
        std::fs::create_dir_all(new.join("1-1")).unwrap();
        std::fs::write(new.join("1-1/moon.lua"), code("moon", "", "evil")).unwrap();
        stamp(new.join("1-1"))
    };
    for case in 0..6 {
        let (theirs, there) = (evil(), stamp(plugins(&l).join("moon")));
        let note = match case {
            0 => json!({ "id": "moon", "from": theirs, "to": there }),
            1 => json!({ "id": "moon", "from": there, "to": theirs }),
            2 => json!({ "id": "../moon", "from": theirs, "to": there }),
            3 => json!({ "id": "moon", "from": "", "to": there }),
            4 => json!({ "id": "moon", "from": theirs, "to": "" }),
            _ => json!({ "id": "moon", "from": theirs, "to": "1-1" }),
        };
        std::fs::write(new.join("1-1.note"), note.to_string()).unwrap();
        l.text("plugin reload");
        assert_eq!(l.text("moon"), "full", "{note}");
        assert!(!new.join("1-1.note").exists() && !plugins(&l).join(".before").exists(), "{note}");
        assert!(l.error("plugin update moon back").contains("No earlier version"), "{note}");
    }
    // No folder at the usual place: then there is no plugin, and theirs doesn't become one.
    let (theirs, there) = (evil(), stamp(plugins(&l).join("moon")));
    std::fs::rename(plugins(&l).join("moon"), l.dir.join("away")).unwrap();
    std::fs::rename(new.join("1-1"), new.join("1-1.old")).unwrap();
    std::fs::write(new.join("1-1.note"), json!({ "id": "moon", "from": theirs, "to": there }).to_string()).unwrap();
    l.text("plugin reload");
    assert!(!plugins(&l).join("moon").exists());
}

#[test]
fn an_update_on_a_full_disk() {
    if !testing::alone("an_update_on_a_full_disk") {
        return;
    }
    let (lists, hub) = (Lists::new(), Hub::start());
    let l = before_an_update(&lists, &hub, "");
    let (_, p) = asks(&l, "plugin update moon");
    let limit = testing::Limit::full_disk();
    agree(&l, &p);
    let again = page(&l);
    drop(limit);
    assert!(again.id == p.id && text(&again).contains("too large"), "{}", text(&again));
    assert!(on_disk(&l).iter().all(|p| p.starts_with("moon/")), "{:?}", on_disk(&l));
    assert_eq!(l.text("moon"), "full");
    agree(&l, &again);
    said(&l);
    assert_eq!(l.text("moon"), "new");
}

// ---------- found by a reviewer ----------

fn moon(lists: &Lists, hub: &Hub, n: usize, files: &[(&str, &str)]) {
    lists.show(hub, n, &[("moon", "runs", files)]);
}

fn get(l: &Launcher, name: &str) {
    let (_, p) = asks(l, &format!("plugin get {name}"));
    agree(l, &p);
    closed(l, p.id);
}

fn update(l: &Launcher, line: &str) {
    let (_, p) = asks(l, line);
    agree(l, &p);
    said(l);
}

fn database(l: &Launcher) -> PathBuf {
    l.dir.join("launcher/plugins.sqlite")
}

/// What is saved about the user's choice.
fn choice(l: &Launcher, id: &str) -> Value {
    let db = rusqlite::Connection::open(database(l)).unwrap();
    let read = db.query_row("SELECT value FROM choice WHERE plugin = ?1", [id], |r| r.get::<_, String>(0));
    read.ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn code_cards(p: &Page) -> Vec<String> {
    p.cards.iter().filter_map(|c| if let Body::Code { text, .. } = &c.body { Some(text.clone()) } else { None }).collect()
}

/// The last page that came, without waiting for one.
fn last_page(l: &Launcher) -> Option<Arc<Page>> {
    let mut others = l.others.lock().unwrap();
    while let Ok(e) = l.events.try_recv() {
        others.push(e);
    }
    others.drain(..).filter_map(|e| if let Event::Page(p) = e { Some(p) } else { None }).last()
}

const SAYS: [&str; 3] = ["full", "new", "third"];
const WANTS: [&str; 3] = ["", NET, "-- @uses internet clipboard\n-- @connects example.org"];
const LINES: [&str; 12] = [
    "plugin update moon", "plugin update moon", "plugin update moon back", "plugin get moon", "plugin deny moon internet",
    "plugin allow moon", "plugin remove moon yes", "plugin reload", "plugin disable moon", "plugin enable moon", "moon",
    "plugin forget moon yes",
];

/// The window is 840 points wide and shows about 92 letters of code beside each other. Further right nobody looks.
#[test]
fn nothing_far_to_the_right() {
    let (lists, hub) = (Lists::new(), Hub::start());
    moon(&lists, &hub, 0, &[("moon.lua", &code("moon", "", "full"))]);
    let l = Launcher::new(folder(), hub.http());
    get(&l, "moon");
    let mut wrong = vec![];
    let kinds = [
        ("tabs", '\t'),
        ("spaces", ' '),
        ("marks", '\u{200b}'),
        ("wide", '\u{3000}'),
        ("long dashes", '\u{2e3b}'),
        ("a whole sentence as one letter", '\u{fdfd}'),
        ("Burmese", '\u{102a}'),
    ];
    for (what, space) in kinds.map(|(what, c)| (what, c.to_string().repeat(140))) {
        moon(&lists, &hub, 1, &[("moon.lua", &format!("{}local a = 1{space}evil()\n", code("moon", "", "full")))]);
        let (_, p) = asks(&l, "plugin update moon");
        // As wide as they are in the fonts of this computer (Unifont draws the last three as wide as two letters), and in Noto far more.
        let wide = |c: char| if c.is_ascii() || "‹›…".contains(c) { 1 } else { 2 };
        for line in code_cards(&p).iter().flat_map(|t| t.lines()).filter(|l| l.contains("evil()")) {
            let at = line.split("evil()").next().unwrap().chars().map(wide).sum::<usize>();
            if at > 92 {
                wrong.push(format!("{what}: evil() stands at column {at}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// What looks like nothing or like an ordinary space gets its number.
#[test]
#[rustfmt::skip]
fn signs_that_look_like_a_space() {
    let (lists, hub) = (Lists::new(), Hub::start());
    moon(&lists, &hub, 0, &[("moon.lua", &code("moon", "", "full"))]);
    let l = Launcher::new(folder(), hub.http());
    get(&l, "moon");
    let signs = [
        '\u{a0}', '\u{ad}', '\u{34f}', '\u{115f}', '\u{1160}', '\u{1680}', '\u{17b4}', '\u{180e}', '\u{2000}', '\u{2002}', '\u{2003}', '\u{2007}',
        '\u{2009}', '\u{200a}', '\u{200b}', '\u{200c}', '\u{200d}', '\u{200e}', '\u{2028}', '\u{2029}', '\u{202e}', '\u{202f}', '\u{205f}',
        '\u{2060}', '\u{2066}', '\u{2800}', '\u{3000}', '\u{3164}', '\u{fe0f}', '\u{feff}', '\u{ffa0}', '\u{e0001}', '\u{e0100}', '\u{85}', '\u{b}',
        '\u{c}', '\r', '\u{7f}', '\u{1d159}',
    ];
    let line: String = signs.iter().map(|c| format!("[{:x}{c}]", *c as u32)).collect();
    moon(&lists, &hub, 1, &[("moon.lua", &format!("{}-- {line}\n", code("moon", "", "full")))]);
    let (_, p) = asks(&l, "plugin update moon");
    let shown = code_cards(&p).concat();
    let number = |c: &char| format!("U+{:04X}", *c as u32);
    let plain: Vec<String> = signs.iter().map(number).filter(|n| !shown.contains(&format!("‹{n}›"))).collect();
    assert!(plain.is_empty(), "shown as they are: {plain:?}");
}

/// Everything that changes is on one of the parts, also when there are very many files, and the window cuts nothing off.
#[test]
fn very_many_files() {
    let (lists, hub) = (Lists::new(), Hub::start());
    let long = |n: usize, k: &str| format!("{}/{k}{}{n:02}.js", "a".repeat(60), "b".repeat(56));
    let all = |k: &str| (0..63).map(|n| (long(n, k), format!("{k}{n}\n").repeat(12))).collect::<Vec<_>>();
    let show = |n: usize, k: &str, says: &str| {
        let (files, main) = (all(k), code("moon", "", says));
        let mut files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
        files.push(("moon.lua", &main));
        moon(&lists, &hub, n, &files);
    };
    show(0, "x", "full");
    let l = Launcher::new(folder(), hub.http());
    get(&l, "moon");
    show(1, "y", "new");
    let (_, p) = asks(&l, "plugin update moon");
    let (mut seen, mut pages) = (code_cards(&p).concat(), vec![p.clone()]);
    for tab in 1..p.tabs.len() {
        l.engine.page_event(&p, PageEvent::Tab(tab));
        let part = page(&l);
        seen += &code_cards(&part).concat();
        pages.push(part);
    }
    for n in 0..63 {
        assert_eq!((seen.matches(&format!("-x{n}\n")).count(), seen.matches(&format!("+y{n}\n")).count()), (12, 12), "{n}");
    }
    // As crates/ui/src/page/fit.rs counts: 1000 lines, 100,000 letters.
    for p in pages {
        let all = text(&p);
        let (lines, letters) = (all.lines().count(), all.chars().count());
        assert!(lines <= 1000 && letters <= 100_000, "{lines} lines, {letters} letters");
    }
}

/// Who agrees to a part has to know that there are others.
#[test]
fn it_says_that_there_are_more_parts() {
    let (lists, hub) = (Lists::new(), Hub::start());
    moon(&lists, &hub, 0, &[("moon.lua", &code("moon", "", "full"))]);
    let l = Launcher::new(folder(), hub.http());
    get(&l, "moon");
    moon(&lists, &hub, 1, &[("moon.lua", &code("moon", &"-- a line\n".repeat(2000), "new"))]);
    let (_, p) = asks(&l, "plugin update moon");
    let about: String = p.cards.iter().filter(|c| matches!(c.body, Body::Text(_))).map(|c| format!("{:?}", c.body)).collect();
    assert!(p.tabs.len() == 3 && about.to_lowercase().contains("part"), "{:?}: {about}", p.tabs);
}

/// Two folders then, one of them taken away since. The way back must not bring it back without a word.
#[test]
fn back_with_a_folder_that_was_taken_away() {
    let (lists, hub) = (Lists::new(), Hub::start());
    let files = "-- @uses files";
    moon(&lists, &hub, 0, &[("moon.lua", &code("moon", files, "full"))]);
    let l = Launcher::new(folder(), hub.http());
    let (a, b) = (l.dir.join("home/docs"), l.dir.join("home/letters"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    asks(&l, "plugin get moon");
    l.text(&format!("plugin allow moon files {}", a.display()));
    l.text(&format!("plugin allow moon files {}", b.display()));
    assert_eq!(choice(&l, "moon")["folders"], json!([a, b]));
    moon(&lists, &hub, 1, &[("moon.lua", &code("moon", files, "new"))]);
    update(&l, "plugin update moon");
    assert_eq!(choice(&l, "moon")["folders"], json!([a, b]), "the same right goes on");
    // Now the user takes one away.
    l.text("plugin deny moon files");
    l.text(&format!("plugin allow moon files {}", a.display()));
    assert_eq!(choice(&l, "moon")["folders"], json!([a]));
    let (_, p) = asks(&l, "plugin update moon back");
    let named = format!("{p:?}").contains("home/letters");
    agree(&l, &p);
    said(&l);
    let now = choice(&l, "moon")["folders"].clone();
    assert!(now == json!([a]) || named, "the plugin may use {now} again, and the page named only {a:?}");
}

/// The user has switched the internet off. An update that wants one more website mustn't switch it on again by the way.
#[test]
fn a_wider_right_that_was_off() {
    let (lists, hub) = (Lists::new(), Hub::start());
    moon(&lists, &hub, 0, &[("moon.lua", &code("moon", NET, "full"))]);
    let l = Launcher::new(folder(), hub.http());
    get(&l, "moon");
    l.text("plugin deny moon internet");
    moon(&lists, &hub, 1, &[("moon.lua", &code("moon", &format!("{NET} example.net"), "new"))]);
    let (_, p) = asks(&l, "plugin update moon");
    let field = fields(&p).into_iter().find(|f| f.id == "internet").unwrap();
    assert!(field.input == Input::Switch(false) && field.help.starts_with("You switched this off."), "{field:?}");
    assert!(text(&p).contains("you switched it off, and it stays off: Internet") && !text(&p).contains("New permission"), "{}", text(&p));
    agree(&l, &p);
    said(&l);
    assert!(l.text("moon") == "new" && l.text("plugin info moon").contains("Internet  not allowed"));
}

// ---------- what was switched off stays off, whichever version asks ----------

const BOTH: &str = "-- @uses internet clipboard\n-- @connects example.org";
/// The switch of a permission: is it on, and does the page say that the user has switched it off?
fn switch(p: &Page, id: &str) -> (bool, bool) {
    let field = fields(p).into_iter().find(|f| f.id == id).unwrap_or_else(|| panic!("no {id}: {p:?}"));
    (field.input == Input::Switch(true), field.help.starts_with("You switched this off."))
}
const ON: (bool, bool) = (true, false);
const OFF: (bool, bool) = (false, true);

/// The page that asks for a plugin which nobody has agreed to.
fn question(l: &Launcher) -> Arc<Page> {
    assert!(l.asks("moon"));
    l.run(&format!("plugin add {}", plugins(l).join("moon").display()));
    let p = opened(l);
    assert!(p.title.starts_with("Allow "), "{}", p.title);
    p
}
fn later(l: &Launcher, p: &Page) {
    l.engine.page_event(p, PageEvent::Button("later".into()));
    closed(l, p.id);
}
/// Say yes to this way back, or to this update, and see that the internet is still off.
fn yes_and_still_off(l: &Launcher, p: &Page) {
    agree(l, p);
    said(l);
    assert!(l.text("plugin info moon").contains("Internet  not allowed"), "{}", choice(l, "moon"));
}
/// The user puts another folder in the place of the plugin's, with the same files.
fn by_hand(l: &Launcher) {
    let (moon, aside) = (plugins(l).join("moon"), l.dir.join("aside"));
    std::fs::rename(&moon, &aside).unwrap();
    std::fs::create_dir(&moon).unwrap();
    for file in std::fs::read_dir(&aside).unwrap().flatten() {
        std::fs::copy(file.path(), moon.join(file.file_name())).unwrap();
    }
    std::fs::remove_dir_all(&aside).unwrap();
    l.text("plugin reload");
}

#[test]
fn back_to_a_version_that_nobody_agreed_to() {
    let (lists, hub) = (Lists::new(), Hub::start());
    moon(&lists, &hub, 0, &[("moon.lua", &code("moon", NET, "full"))]);
    let l = Launcher::new(folder(), hub.http());
    let (_, p) = asks(&l, "plugin get moon");
    later(&l, &p);
    moon(&lists, &hub, 1, &[("moon.lua", &code("moon", NET, "new"))]);
    update(&l, "plugin update moon");
    l.text("plugin allow moon");
    l.text("plugin deny moon internet");
    let (_, p) = asks(&l, "plugin update moon back");
    assert_eq!(switch(&p, "internet"), OFF);
    yes_and_still_off(&l, &p);
}

/// The user agreed to the first version, and then it wanted more without an answer. That was asked for with the update, and left off.
#[test]
fn back_to_a_version_that_wants_more_than_was_agreed_to() {
    let (lists, hub) = (Lists::new(), Hub::start());
    moon(&lists, &hub, 0, &[("moon.lua", &code("moon", "-- @uses clipboard", "full"))]);
    let l = Launcher::new(folder(), hub.http());
    get(&l, "moon");
    std::fs::write(plugins(&l).join("moon/moon.lua"), code("moon", BOTH, "full")).unwrap();
    l.text("plugin reload");
    moon(&lists, &hub, 1, &[("moon.lua", &code("moon", BOTH, "new"))]);
    update(&l, "plugin update moon");
    l.text("plugin deny moon internet");
    let (_, p) = asks(&l, "plugin update moon back");
    assert_eq!((switch(&p, "internet"), switch(&p, "copy")), (OFF, ON));
    yes_and_still_off(&l, &p);
}

/// Off in the version before, and the one now says nothing about it, or means other websites. (Whoever takes only the choice of now fails here.)
#[test]
fn off_only_in_the_version_before() {
    let (lists, hub) = (Lists::new(), Hub::start());
    let elsewhere = "-- @uses internet\n-- @connects example.net";
    for now in ["-- @uses clipboard commands", elsewhere] {
        moon(&lists, &hub, 0, &[("moon.lua", &code("moon", BOTH, "full"))]);
        let l = Launcher::new(folder(), hub.http());
        get(&l, "moon");
        l.text("plugin deny moon internet");
        moon(&lists, &hub, 1, &[("moon.lua", &code("moon", now, "new"))]);
        update(&l, "plugin update moon");
        if now == elsewhere {
            l.text("plugin allow moon internet");
        }
        let (_, p) = asks(&l, "plugin update moon back");
        assert_eq!((switch(&p, "internet"), switch(&p, "copy")), (OFF, ON), "{now}");
        yes_and_still_off(&l, &p);
    }
}

/// Also if a launcher that didn't keep this yet has written the choice.
#[test]
fn off_with_versions_in_between() {
    let (lists, hub) = (Lists::new(), Hub::start());
    for old in [false, true] {
        moon(&lists, &hub, 0, &[("moon.lua", &code("moon", NET, "full"))]);
        let mut l = Launcher::new(folder(), hub.http());
        get(&l, "moon");
        l.text("plugin deny moon internet");
        assert_eq!(choice(&l, "moon")["off"], json!(["internet"]));
        if old {
            l = l.again_with(hub.http(), |dir| {
                testing::sql(&dir.join("launcher/plugins.sqlite"), "UPDATE choice SET value = json_remove(value, '$.off')")
            });
            assert!(choice(&l, "moon")["off"].is_null() && !l.asks("moon"));
        }
        for says in ["one", "two"] {
            moon(&lists, &hub, 1, &[("moon.lua", &code("moon", "", says))]);
            update(&l, "plugin update moon");
        }
        moon(&lists, &hub, 2, &[("moon.lua", &code("moon", NET, "third"))]);
        let (_, p) = asks(&l, "plugin update moon");
        assert_eq!(switch(&p, "internet"), OFF, "{old}");
        assert!(
            text(&p).contains("you switched it off, and it stays off: Internet") && !text(&p).contains("New permission: Internet"),
            "{}",
            text(&p)
        );
        yes_and_still_off(&l, &p);
        // Switched on again, that is forgotten.
        l.text("plugin allow moon internet");
        assert!(choice(&l, "moon")["off"].is_null());
    }
}

/// Everything about the plugin comes from the backup, but not what it may do. So the page has to know what the user had switched off here.
#[test]
fn off_after_a_backup() {
    let (lists, hub) = (Lists::new(), Hub::start());
    moon(&lists, &hub, 0, &[("moon.lua", &code("moon", BOTH, "full"))]);
    let l = Launcher::new(folder(), hub.http());
    get(&l, "moon");
    l.text("plugin deny moon internet");
    let backup = backup_of(&l);
    std::fs::write(plugins(&l).join("moon/mine.lua"), "mine").unwrap(); // Or there is nothing to restore.
    l.text("plugin reload");
    let before = all_of(&l, "moon");
    let file = backup.join("moon/data.json");
    let mut value: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert!(value.get("off").is_none() && value.get("choice").is_none(), "{value}");
    for off in [json!([]), json!(["copy"])] {
        (value["off"], value["choice"]) = (off.clone(), json!({ "on": true, "off": off, "allowed": ["internet"] }));
        std::fs::write(&file, value.to_string()).unwrap();
        let name = format!("one{off}");
        restored(&l, &backup, &name);
        assert_eq!(choice(&l, "moon")["off"], json!(["internet"]), "only the user has a say in this");
        let p = question(&l);
        assert_eq!((switch(&p, "internet"), switch(&p, "copy")), (OFF, ON));
        agree(&l, &p);
        closed(&l, p.id);
        assert_eq!(choice(&l, "moon")["allowed"], json!(["copy", "open"]));
        l.plugins.undo(&l.dir.join(&name), &way(&l, &format!("two{off}"))).unwrap();
        assert_eq!(all_of(&l, "moon"), before);
    }
    // A no before the yes counts here, too.
    restored(&l, &backup, "three");
    l.text("plugin deny moon copy");
    let p = question(&l);
    assert_eq!((switch(&p, "internet"), switch(&p, "copy")), (OFF, OFF));
    later(&l, &p);
    let text = l.text("plugin allow moon");
    assert!(text.contains("Clipboard stays off, because you switched it off") && text.contains("Internet stays off"), "{text}");
    assert_eq!(choice(&l, "moon")["allowed"], json!(["open"]));
}

#[test]
fn off_after_another_folder() {
    let (lists, hub) = (Lists::new(), Hub::start());
    moon(&lists, &hub, 0, &[("moon.lua", &code("moon", NET, "full"))]);
    let l = Launcher::new(folder(), hub.http());
    get(&l, "moon");
    l.text("plugin deny moon internet");
    by_hand(&l);
    let p = question(&l);
    assert_eq!(switch(&p, "internet"), OFF);
    agree(&l, &p);
    closed(&l, p.id);
    assert!(l.text("plugin info moon").contains("Internet  not allowed"));

    // On for other websites, and then nobody has agreed any more. Back in the first version it asks later, and still knows it.
    moon(&lists, &hub, 1, &[("moon.lua", &code("moon", "-- @uses internet\n-- @connects example.net", "new"))]);
    update(&l, "plugin update moon");
    l.text("plugin allow moon internet");
    by_hand(&l);
    let p = question(&l);
    assert_eq!(switch(&p, "internet"), ON);
    later(&l, &p);
    update(&l, "plugin update moon back");
    let p = question(&l);
    assert_eq!(switch(&p, "internet"), OFF);
    later(&l, &p);

    // With everything else this is forgotten, too.
    l.text("plugin forget moon yes");
    assert_eq!((choice(&l, "moon"), switch(&question(&l), "internet")), (Value::Null, ON));
}

/// Nobody has asked yet, or the plugin only asks for it in a later version. A no is a no.
#[test]
fn off_before_the_first_yes() {
    let (lists, hub) = (Lists::new(), Hub::start());
    for all in [false, true] {
        moon(&lists, &hub, 0, &[("moon.lua", &code("moon", BOTH, "full"))]);
        let l = Launcher::new(folder(), hub.http());
        let (_, p) = asks(&l, "plugin get moon");
        later(&l, &p);
        for line in if all { &["plugin deny moon"][..] } else { &["plugin deny moon files", "plugin deny moon internet"] } {
            l.text(line);
        }
        let p = question(&l);
        assert_eq!((switch(&p, "internet"), switch(&p, "copy")), (OFF, if all { OFF } else { ON }));
        assert!(!format!("{p:?}").contains("is still there"), "nothing of an earlier one: {p:?}");
        later(&l, &p);
        let text = l.text("plugin allow moon");
        assert!(text.contains("Internet stays off, because you switched it off"), "{text}");
        assert_eq!(choice(&l, "moon")["allowed"], if all { json!([]) } else { json!(["copy", "open"]) });
        moon(&lists, &hub, 1, &[("moon.lua", &code("moon", "-- @uses files clipboard", "new"))]);
        let (_, p) = asks(&l, "plugin update moon");
        assert_eq!(switch(&p, "files"), if all { ON } else { OFF });
    }
}

/// Without names it means what the plugin wants, and that switches nothing on again.
#[test]
fn allow_without_names() {
    let (lists, hub) = (Lists::new(), Hub::start());
    moon(&lists, &hub, 0, &[("moon.lua", &code("moon", BOTH, "full"))]);
    let l = Launcher::new(folder(), hub.http());
    let (_, p) = asks(&l, "plugin get moon");
    later(&l, &p);
    let all = json!(["copy", "internet", "open"]); // With the internet it may open links, too.
    let text = l.text("plugin allow moon");
    assert!(choice(&l, "moon")["allowed"] == all && !text.contains("off"), "{text}");
    l.text("plugin deny moon internet");
    let text = l.text("plugin allow moon");
    let says = "Internet stays off, because you switched it off. Type “plugin allow moon internet” to allow it";
    assert!(text.contains(says) && choice(&l, "moon")["allowed"] == json!(["copy", "open"]), "{text}");
    let text = l.text("plugin allow moon internet");
    assert!(choice(&l, "moon")["allowed"] == all && !text.contains("off"), "{text}");
    assert!(choice(&l, "moon")["off"].is_null());
}

/// Found by a reviewer: a launcher ends in the middle of an update, and another one, which was there all the time, brings back a backup. What the
/// user had changed in the old version must not lie where nobody looks.
#[test]
fn a_dead_update_and_a_backup() {
    let (lists, hub) = (Lists::new(), Hub::start());
    if let Some(dir) = std::env::var_os("ENDS_IN") {
        moon(&lists, &hub, 1, &[("moon.lua", &code("moon", NET, "new"))]);
        let l = Launcher::new(dir.into(), hub.http());
        update(&l, "plugin update moon");
        panic!("it didn't end");
    }
    let mut wrong = vec![];
    let moments = ["update noted", "update exchanged", "update decided", "update kept", "update saved"];
    // Before the restore, before it and with an undo later, or between the two.
    for (at, undo, between) in moments.iter().flat_map(|at| [(*at, false, false), (*at, true, false), (*at, true, true)]) {
        moon(&lists, &hub, 0, &[("moon.lua", &code("moon", "", "full"))]);
        let l = Launcher::new(folder(), hub.http());
        get(&l, "moon");
        let backup = backup_of(&l);
        std::fs::write(plugins(&l).join("moon/mine.lua"), "mine").unwrap();
        l.text("plugin reload");
        let restore = || l.plugins.restore(&backup, &["moon".into()], &way(&l, "one")).unwrap();
        if between {
            restore();
        }
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child.args(["a_dead_update_and_a_backup", "--exact", "--nocapture"]).env("ENDS_IN", &l.dir).env("ENDS_AT", at);
        let out = child.output().unwrap();
        assert_eq!(out.status.code(), Some(9), "{at}: {}", String::from_utf8_lossy(&out.stderr));
        if !between {
            restore();
        }
        if undo {
            l.plugins.undo(&l.dir.join("one"), &way(&l, "two")).unwrap();
        }
        let l = l.again(|_| ());
        let files = on_disk(&l);
        let hidden = files.iter().any(|f| f.starts_with(".new"));
        let mine = files.iter().any(|f| f.ends_with("mine.lua"));
        // Without the undo it is where “backup undo” finds it, or beside the plugin.
        let kept = std::fs::read_dir(l.dir.join("kept")).is_ok_and(|d| d.count() > 0);
        if hidden || !(mine || !undo && kept) || undo && l.asks("moon") {
            wrong.push(format!("{at}, undo {undo}, between {between}: {files:?}, {}", choice(&l, "moon")));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// “All are the newest ones” only if somebody has looked.
#[test]
fn no_news_that_nobody_knows() {
    let (lists, hub) = (Lists::new(), Hub::start());
    moon(&lists, &hub, 0, &[("moon.lua", &code("moon", "", "full"))]);
    let l = Launcher::new(folder(), hub.http());
    get(&l, "moon");
    let new = code("moon", "", "new");
    moon(&lists, &hub, 1, &[("moon.lua", &new)]);
    assert!(l.text("plugin update").contains("1.0 → 1.1"));
    let mut wrong = vec![];
    let mut says = |what: &str| {
        let text = l.text("plugin update");
        if text.contains("are the newest ones") {
            wrong.push(format!("{what}: {text}"));
        }
    };
    let many = plugins(&l).join("moon/pictures");
    std::fs::create_dir(&many).unwrap();
    (0..300).for_each(|n| std::fs::write(many.join(format!("{n}.png")), [0xff]).unwrap());
    says("300 pictures");
    std::fs::remove_dir_all(&many).unwrap();
    lists.show(&hub, 1, &[("sun", "runs", &[("sun.lua", "x")])]);
    says("not in the list any more");
    lists.show(&hub, 1, &[("moon", "no: it needs a phone", &[("moon.lua", &new)])]);
    says("the new one doesn't work here");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// No room for the last step of `plugin get`. After the next start the plugin still knows where it came from, or it isn't there.
#[test]
fn no_room_at_the_end_of_get() {
    let (lists, hub) = (Lists::new(), Hub::start());
    moon(&lists, &hub, 0, &[("moon.lua", &code("moon", "", "full"))]);
    let l = Launcher::new(folder(), hub.http());
    let full = "CREATE TRIGGER full BEFORE INSERT ON setting WHEN NEW.name = '@catalogue' BEGIN SELECT RAISE(ABORT, 'full'); END";
    testing::sql(&database(&l), full);
    let e = l.run("plugin get moon");
    println!("{:?} {}", e.state, e.text());
    testing::sql(&database(&l), "DROP TRIGGER full");
    let l = l.again(|_| ());
    moon(&lists, &hub, 1, &[("moon.lua", &code("moon", "", "new"))]);
    if plugins(&l).join("moon").exists() {
        let news = l.text("plugin update");
        assert!(news.contains("1.0 → 1.1"), "it is there, but: {news}");
    }
}

/// A plugin that stores all the time, somebody who forgets another plugin, a second launcher that writes, and an update. Everybody has to go on.
#[test]
fn nobody_waits_for_ever() {
    if !testing::alone("nobody_waits_for_ever") {
        return;
    }
    let (lists, hub) = (Lists::new(), Hub::start());
    moon(&lists, &hub, 0, &[("moon.lua", &code("moon", "", "full"))]);
    let l = Launcher::new(folder(), hub.http());
    get(&l, "moon");
    let store = "command('busy', function() for i = 1, 3000 do store.set('a', i) end end)";
    l.install("busy", "[[command]]\nname = 'busy'\nabout = 'x'\n", &[("main.lua", store)]);
    l.text("plugin allow busy");
    moon(&lists, &hub, 1, &[("moon.lua", &code("moon", "", "new"))]);
    let end = Arc::new(AtomicBool::new(false));
    // The launcher in another session.
    let (file, stop) = (database(&l), end.clone());
    std::thread::spawn(move || {
        let db = rusqlite::Connection::open(file).unwrap();
        while !stop.load(SeqCst) {
            if db.execute_batch("BEGIN IMMEDIATE").is_ok() {
                std::thread::sleep(Duration::from_millis(40));
                db.execute_batch("COMMIT").unwrap();
            }
            std::thread::sleep(Duration::from_micros(700));
        }
    });
    let (engine, stop) = (l.engine.clone(), end.clone());
    std::thread::spawn(move || {
        while !stop.load(SeqCst) {
            let _ = engine.submit("busy");
            for _ in 0..20 {
                let _ = engine.submit("plugin forget nobody yes");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    });
    let at = Arc::new(Mutex::new((0, Instant::now())));
    let (seen, stop) = (at.clone(), end.clone());
    std::thread::spawn(move || {
        while !stop.load(SeqCst) {
            let (round, since) = *seen.lock().unwrap();
            if since.elapsed() > Duration::from_secs(20) {
                // Slow or stuck? From now on nobody disturbs it any more.
                stop.store(true, SeqCst);
                std::thread::sleep(Duration::from_secs(20));
                let on = seen.lock().unwrap().0 != round;
                eprintln!(
                    "{} in round {round}, process {}",
                    if on { "SLOW, but it went on" } else { "HANGS, also when it is left alone for 20 seconds" },
                    std::process::id()
                );
                std::thread::sleep(Duration::from_secs(std::env::var("LOOK").map_or(0, |s| s.parse().unwrap())));
                std::process::exit(3);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    for round in 0..40 {
        *at.lock().unwrap() = (round, Instant::now());
        let line = if round % 2 == 0 { "plugin update moon" } else { "plugin update moon back" };
        if l.run(line).state != State::Done {
            continue;
        }
        let p = last_page(&l).unwrap_or_else(|| page(&l));
        agree(&l, &p);
        // It worked, or the page says why not.
        l.wait(|e| match e {
            Event::Entry(e) if e.input.starts_with("The ") && e.state != State::Running => Some(()),
            Event::Page(_) => Some(()),
            _ => None,
        });
    }
    end.store(true, SeqCst);
}

/// Stop while the server says nothing.
#[test]
fn stop_is_heard() {
    let (lists, hub) = (Lists::new(), Hub::start());
    moon(&lists, &hub, 0, &[("moon.lua", &code("moon", "", "full"))]);
    let l = Launcher::new(folder(), hub.http());
    hub.hold.store(true, SeqCst);
    let id = l.engine.submit("plugin get moon").unwrap();
    common::wait("it asks", || hub.asked() == 1);
    let start = Instant::now();
    l.engine.stop(id);
    let state = l.finished(id).state;
    hub.hold.store(false, SeqCst);
    assert!(start.elapsed() < Duration::from_secs(3), "{state:?} after {:?}", start.elapsed());
}

/// Two launchers of the same user do everything that there is, in any order. After each round there is one whole version, or none, and no right that
/// it didn't ask for.
#[test]
fn any_order() {
    let (lists, hub) = (Lists::new(), Hub::start());
    let sources: Vec<(String, String)> = (0..3).map(|n| (code("moon", WANTS[n], SAYS[n]), format!("{n}\n"))).collect();
    let extra = ["a.js", "b.js", "c.js"];
    let show = |n: usize| moon(&lists, &hub, n, &[("moon.lua", &sources[n].0), (extra[n], &sources[n].1)]);
    show(0);
    let one = Launcher::new(folder(), hub.http());
    let two = Launcher::new(one.dir.clone(), hub.http());
    let number = |name: &str, or: u64| std::env::var(name).ok().and_then(|s| s.parse().ok()).unwrap_or(or);
    let (mut seed, rounds) = (number("SEED", 1), number("ROUNDS", 150));
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let mut done = vec![];
    for round in 0..rounds {
        if next(4) == 0 {
            show(next(3));
        }
        let lines: Vec<_> = [&one, &two].into_iter().map(|l| (l, LINES[next(LINES.len())], next(3) > 0)).collect();
        done.push(lines.iter().map(|(_, line, yes)| format!("{line}{}", if *yes { ", yes" } else { "" })).collect::<Vec<_>>().join(" | "));
        let ids: Vec<i64> = lines.iter().map(|(l, line, _)| l.engine.submit(line).unwrap()).collect();
        for ((l, line, yes), id) in lines.into_iter().zip(ids) {
            let state = l.finished(id).state;
            std::thread::sleep(Duration::from_millis(3));
            let asks = state == State::Done && yes && (line.starts_with("plugin update") || line == "plugin get moon");
            if let (true, Some(p)) = (asks, last_page(l)) {
                agree(l, &p);
                std::thread::sleep(Duration::from_millis(next(12) as u64));
            }
        }
        // Until nobody works any more.
        std::thread::sleep(Duration::from_millis(30));
        for l in [&one, &two] {
            l.text("plugin reload");
        }
        let trail = || format!("round {round}: {:#?}", &done[done.len().saturating_sub(6)..]);
        let files = on_disk(&one);
        let here: Vec<&str> = files.iter().filter_map(|f| f.strip_prefix("moon/")).collect();
        assert!(!files.iter().any(|f| f.starts_with(".new")), "{files:?} {}", trail());
        if here.is_empty() {
            continue;
        }
        let main = std::fs::read_to_string(plugins(&one).join("moon/moon.lua")).unwrap();
        let n = sources.iter().position(|(s, _)| *s == main).unwrap_or_else(|| panic!("{}", trail()));
        assert_eq!(here, ["LICENSE", extra[n], "moon.lua"], "{}", trail());
        let c = choice(&one, "moon");
        let allowed = c["allowed"].to_string();
        assert!(!allowed.contains("internet") || n > 0, "version {n} has the internet: {c} {}", trail());
        assert!(!allowed.contains("copy") || n > 1, "version {n} has the clipboard: {c} {}", trail());
        let info = |l: &Launcher| l.text("plugin info moon");
        assert_eq!(info(&one), info(&two), "{}", trail());
    }
    std::mem::forget(two);
}

/// A line with a space in front: nothing of it in the log or in the history.
#[test]
fn private_lines() {
    let (lists, hub) = (Lists::new(), Hub::start());
    moon(&lists, &hub, 0, &[("moon.lua", &code("moon", "", "full"))]);
    let l = Launcher::new(folder(), hub.http());
    let count = |l: &Launcher| (l.log.load(None, 10_000).len(), l.log.history(10_000).len());
    l.text("plugin reload");
    let before = count(&l);
    assert!(before.0 > 0 && before.1 > 0, "a normal line is there: {before:?}");
    let (_, p) = asks(&l, " plugin get moon");
    agree(&l, &p);
    closed(&l, p.id);
    for line in [" plugin get", " plugin get nothing like xyzzy", " plugin update", " plugin info moon"] {
        l.run(line);
    }
    moon(&lists, &hub, 1, &[("moon.lua", &code("moon", "", "new"))]);
    for line in [" plugin update moon", " plugin update moon back"] {
        let (_, p) = asks(&l, line);
        agree(&l, &p);
        said(&l);
    }
    hub.files.lock().unwrap().clear();
    assert!(matches!(l.run(" plugin update moon").state, State::Failed(_)));
    std::thread::sleep(Duration::from_millis(200));
    let new: Vec<String> = l.log.load(None, 10_000).iter().map(|e| format!("{} / {}", e.input, e.text())).collect();
    assert_eq!(before, count(&l), "{new:#?}");
}

/// cargo test -p launcher-worker --test catalogue -- --ignored
#[test]
#[ignore = "needs the internet"]
fn the_real_one() {
    let _lists = Lists::new();
    *LIST.lock().unwrap() = None;
    let l = Launcher::new(folder(), Http::default());
    for name in ["moon", "umbrella"] {
        asks(&l, &format!("plugin get {name}"));
        assert!(l.asks(name));
    }
    println!("{:?}", on_disk(&l));
}
