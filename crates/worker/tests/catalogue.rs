//! `plugin get` and `plugin update`, with a small web server and a list made here, both hostile where they can be.
mod common;
use common::{Launcher, folder};
use launcher_core::page::{Body, Field, Input};
use launcher_core::{Action, Block, Entry, Event, Page, PageEvent, State};
use launcher_plugins::{Http, LIST, checksum, testing};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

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
    let mut others = l.others.lock().unwrap();
    let pages: Vec<Arc<Page>> = others.drain(..).filter_map(|e| if let Event::Page(p) = e { Some(p) } else { None }).collect();
    drop(others);
    (text, pages.last().cloned().unwrap_or_else(|| page(l)))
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
    let on = |f: Field| if let Input::Switch(on) = f.input { Some((f.id, json!(on))) } else { None };
    l.engine.page_event(p, PageEvent::Submit { card: "permissions".into(), values: fields(p).into_iter().filter_map(on).collect() });
}
fn closed(l: &Launcher, id: u64) {
    l.wait(|e| if let Event::ClosePage { page, .. } = e { (*page == id).then_some(()) } else { None });
}
/// What a yes writes into the log.
fn said(l: &Launcher) -> Entry {
    l.wait(
        |e| {
            if let Event::Entry(e) = e { (e.input.starts_with("The ") && e.state != State::Running).then(|| Entry::clone(e)) } else { None }
        },
    )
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
    assert_eq!((question.title.as_str(), fields(&question)[0].id.as_str(), hub.asked()), ("Allow The moon?", "internet", 2));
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
    assert_eq!((p.by.as_str(), p.title.as_str(), p.tabs.len()), ("Permissions", "Update The moon to 1.1?", 0));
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
        let (_, p) = asks(&l, if update { "plugin update moon" } else { "plugin get moon" });
        agree(&l, &p);
        said(&l);
        panic!("it didn't end");
    }
    let moments = ["get noted", "get placed", "update noted", "update exchanged", "update decided", "update kept", "update saved"];
    for (at, lives) in moments.iter().flat_map(|at| [(*at, false), (*at, true)]) {
        let update = at.starts_with("update");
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
            "get noted" => assert_eq!(files, Vec::<String>::new()),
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
