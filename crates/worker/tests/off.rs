//! What is switched off, or gone, does nothing any more, also when it saw it coming.
mod common;
use common::{Launcher, folder, write};
use launcher_plugins::Http;
use std::io::{Read, Write};
use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
use std::time::Duration;

/// A search holds on until the user has switched its plugin off. Its end must not prepare a worker for the next search.
#[test]
fn off_is_off() {
    let started = Arc::new(AtomicUsize::new(0));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (at, count) = (listener.local_addr().unwrap(), started.clone());
    std::thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            let count = count.clone();
            std::thread::spawn(move || {
                let mut b = [0; 2000];
                let n = s.read(&mut b).unwrap_or(0);
                if b[..n].windows(5).any(|w| w == b"/slow") {
                    std::thread::sleep(Duration::from_secs(2));
                } else {
                    count.fetch_add(1, Ordering::SeqCst);
                }
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
            });
        }
    });
    let l = Launcher::new(folder(), Http::with_server(at));
    let rain = l.dir.join("code/rain");
    let code = "http.get('https://api.example.org/started') search(function(t) if t:find('plugin') then http.get('https://api.example.org/slow') end return {} end)";
    write(&rain, "rain", "[search]\nwhy = 'x'\n[permissions]\ninternet = { hosts = ['api.example.org'], why = 'x' }\n", &[("main.lua", code)]);
    l.engine.opened();
    for line in ["plugin disable rain", "plugin remove rain yes"].repeat(4) {
        if l.engine.submit("plugin info rain").is_some_and(|id| l.finished(id).state != launcher_core::State::Done) {
            l.text(&format!("plugin add {}", rain.display()));
            l.text("plugin allow rain");
        }
        l.text("plugin enable rain");
        l.engine.opened();
        std::thread::sleep(Duration::from_millis(400));
        l.engine.search(line);
        std::thread::sleep(Duration::from_millis(80));
        l.text(line);
        std::thread::sleep(Duration::from_millis(20));
        let before = started.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(500));
        assert!(before > 0 && started.load(Ordering::SeqCst) == before, "it started after “{line}”");
    }
}

/// Switched off in the one moment when a search has taken its worker and nobody could stop it.
#[test]
#[ignore = "its own helper sometimes comes too early. A version without that is on its way"]
fn off_while_a_search_takes_its_worker() {
    let started = Arc::new(AtomicUsize::new(0));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (at, count) = (listener.local_addr().unwrap(), started.clone());
    std::thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            count.fetch_add(1, Ordering::SeqCst);
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
        }
    });
    let l = Launcher::bare(folder(), Http::with_server(at));
    let code = "search(function(t) http.get('https://api.example.org/late') return {} end)";
    l.install("late", "[search]\nwhy = 'x'\n[permissions]\ninternet = { hosts = ['api.example.org'], why = 'x' }\n", &[("main.lua", code)]);
    l.text("plugin allow late");
    let wait = |what: &dyn Fn() -> bool| {
        let start = std::time::Instant::now();
        while !what() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    l.engine.opened();
    // Until its worker is there, a search would start one itself.
    std::thread::sleep(Duration::from_millis(800));
    let (engine, hit) = (l.engine.clone(), Arc::new(AtomicUsize::new(0)));
    let hits = hit.clone();
    *launcher_plugins::testing::TAKEN.lock().unwrap() = Some(Box::new(move |id| {
        if id == "late" && hits.fetch_add(1, Ordering::SeqCst) == 0 {
            let off = engine.submit("plugin disable late").unwrap();
            while !engine.log(None, 20).iter().any(|e| e.id == off && e.state == launcher_core::State::Done) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }));
    l.engine.search("weather");
    wait(&|| hit.load(Ordering::SeqCst) > 0);
    std::thread::sleep(Duration::from_millis(700));
    *launcher_plugins::testing::TAKEN.lock().unwrap() = None;
    assert_eq!(started.load(Ordering::SeqCst), 0, "it searched after it was switched off");
}
