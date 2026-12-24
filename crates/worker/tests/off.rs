//! What is switched off, or gone, does nothing any more, also when it was in the middle of something. Nothing here depends on how fast the
//! computer is: the server on the web holds its answers until the launcher has said that the plugin is off.
mod common;
use common::{Launcher, folder, write};
use launcher_core::State;
use launcher_plugins::{Http, testing};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::SeqCst}};
use std::time::{Duration, Instant};

const ROUNDS: usize = 10;

/// Keeps every request from the beginning, and answers none while it holds.
#[derive(Default)]
struct Web {
    asked: Mutex<Vec<String>>,
    hold: AtomicBool,
}
impl Web {
    fn start() -> (Arc<Web>, Http) {
        let (web, listener) = (Arc::new(Web::default()), std::net::TcpListener::bind("127.0.0.1:0").unwrap());
        let (me, at) = (web.clone(), listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                let web = me.clone();
                std::thread::spawn(move || {
                    let mut b = [0; 2000];
                    let n = s.read(&mut b).unwrap_or(0);
                    let head = String::from_utf8_lossy(&b[..n]).into_owned();
                    web.asked.lock().unwrap().push(head.split(' ').nth(1).unwrap_or_default().into());
                    let start = Instant::now();
                    while web.hold.load(SeqCst) && start.elapsed() < Duration::from_secs(5) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
                });
            }
        });
        (web, Http::with_server(at))
    }
    fn count(&self, path: &str) -> usize {
        self.asked.lock().unwrap().iter().filter(|p| *p == path).count()
    }
}

fn wait(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

const RIGHTS: &str = "[search]\nwhy = 'x'\n[permissions]\ninternet = { hosts = ['api.example.org'], why = 'x' }\n";

/// The plugin lies outside the launcher's folder, or the launcher would read it again when it sees the new files.
fn launcher(id: &str, code: &str, http: Http) -> Launcher {
    let l = Launcher::bare(folder(), http);
    write(&l.dir.join("code").join(id), id, RIGHTS, &[("main.lua", code)]);
    write(&l.dir.join("code/other"), "other", "[[command]]\nname = 'other'\n", &[("main.lua", "command('other', function() return 'here' end)")]);
    l.text(&format!("plugin add {}", l.dir.join("code/other").display()));
    l.text("plugin allow other");
    l
}

/// Switch it on, and wait until a worker waits for the next search.
fn on(l: &Launcher, id: &str) {
    if l.run(&format!("plugin info {id}")).state != State::Done {
        l.text(&format!("plugin add {}", l.dir.join("code").join(id).display()));
        l.text(&format!("plugin allow {id}"));
    }
    l.text(&format!("plugin enable {id}"));
    l.engine.opened();
    wait("no worker waits", || l.plugins.waits(id));
}

/// Longer than a worker needs that was started before: these start one after the other.
fn others(l: &Launcher) {
    for _ in 0..8 {
        assert_eq!(l.text("other"), "here");
    }
}

/// A search holds on until the user has switched its plugin off. Its end must not start a worker for the next search.
#[test]
fn off_is_off() {
    let (web, http) = Web::start();
    // Each start asks twice. The answer to the first comes when the plugin is off, so the second shows who still works then.
    let code = "for i = 1, 2 do http.get('https://api.example.org/started') end
        search(function(t) if t:find('plugin') then http.get('https://api.example.org/search') end return {} end)";
    let l = launcher("rain", code, http);
    let mut late = vec![];
    for (round, line) in ["plugin disable rain", "plugin remove rain yes"].repeat(ROUNDS / 2).into_iter().enumerate() {
        on(&l, "rain");
        web.hold.store(true, SeqCst);
        let before = web.count("/search");
        l.engine.search(line);
        wait("no search", || web.count("/search") > before);
        l.text(line);
        let off = web.count("/started");
        web.hold.store(false, SeqCst);
        others(&l);
        if web.count("/started") > off {
            late.push(round);
        }
    }
    assert!(web.count("/started") >= 2 * ROUNDS);
    assert!(late.is_empty(), "it started after it was switched off, in {} of {ROUNDS} rounds: {late:?}", late.len());
}

/// Switched off in the one moment when a search has taken its worker and nobody could stop it.
#[test]
fn off_while_a_search_takes_its_worker() {
    let (web, http) = Web::start();
    let l = launcher("late", "search(function(t) http.get('https://api.example.org/late') return {} end)", http);
    let mut late = vec![];
    for round in 0..ROUNDS {
        on(&l, "late");
        let (engine, off) = (l.engine.clone(), Arc::new(AtomicBool::new(false)));
        let done = off.clone();
        *testing::TAKEN.lock().unwrap() = Some(Box::new(move |id| {
            if id == "late" && !done.load(SeqCst) {
                let entry = engine.submit("plugin disable late").unwrap();
                wait("it wasn't switched off", || engine.log(None, 20).iter().any(|e| e.id == entry && e.state == State::Done));
                done.store(true, SeqCst);
            }
        }));
        let before = web.count("/late");
        l.engine.search("weather");
        wait("the search took no worker", || off.load(SeqCst));
        others(&l);
        if web.count("/late") > before {
            late.push(round);
        }
    }
    *testing::TAKEN.lock().unwrap() = None;
    assert!(late.is_empty(), "it searched after it was switched off, in {} of {ROUNDS} rounds: {late:?}", late.len());
}
