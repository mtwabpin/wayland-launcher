//! What all plugins may use together. One test alone in this program, because it counts processes.
mod common;
use common::{Launcher, folder, server};
use launcher_core::{Event, Source, State};
use launcher_plugins::Http;
use std::time::{Duration, Instant};

/// The workers of this test program.
fn workers() -> usize {
    let mine = |stat: String| {
        let (name, rest) = stat.split_once(") ")?;
        let parent: u32 = rest.split(' ').nth(1)?.parse().ok()?;
        (name.contains("(launcher-worke") && parent == std::process::id() && !rest.starts_with('Z')).then_some(())
    };
    let all = std::fs::read_dir("/proc").unwrap().flatten();
    all.filter_map(|p| std::fs::read_to_string(p.path().join("stat")).ok()).filter_map(mine).count()
}

/// So many are there after a moment, and it stays that way.
fn becomes(n: usize) {
    let start = Instant::now();
    while workers() != n {
        assert!(start.elapsed() < Duration::from_secs(5), "{} workers instead of {n}", workers());
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(workers(), n);
}

#[test]
fn many_plugins_at_once() {
    let (at, _) = server();
    let l = Launcher::new(folder(), Http::with_server(at));

    // Three plugins with four timers each that hang, and then one that is quick.
    let slow: String = (0..4).map(|i| format!("[[timer]]\nname = 't{i}'\nevery = '1h'\n")).collect();
    let web = "[permissions.internet]\nhosts = ['api.example.org']\nwhy = 'x'\n";
    let hang = "http.get('http://api.example.org/hang')";
    let lua: String = (0..4).map(|i| format!("timer('t{i}', function() {hang} end)\n")).collect();
    for id in ["slow-a", "slow-b", "slow-c"] {
        l.install(id, &(slow.clone() + web), &[("main.lua", &lua)]);
        l.text(&format!("plugin allow {id}"));
    }
    becomes(3);
    let start = Instant::now();
    l.install("quick", "[[timer]]\nname = 'now'\nevery = '1h'\n", &[("main.lua", "timer('now', function() log('here') end)")]);
    l.text("plugin allow quick");
    l.wait(|e| matches!(e, Event::Entry(e) if e.state == State::Done && e.text() == "here" && matches!(e.source, Source::Plugin { .. })).then_some(()));
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    for id in ["slow-a", "slow-b", "slow-c"] {
        l.text(&format!("plugin disable {id}"));
    }

    // Eight plugins that all search answer with four workers.
    l.engine.opened();
    for i in 0..8 {
        let lua = "search(function(t) return { { title = t .. settings.n, copy = t } } end)";
        l.install(&format!("s{i}"), &format!("[search]\nwhy = 'x'\n[[setting]]\nname = 'n'\ndefault = {i}\n[permissions.copy]\nwhy = 'x'\n"), &[("main.lua", lua)]);
        l.text(&format!("plugin allow s{i}"));
    }
    for text in ["one", "two", "three"] {
        let n = l.engine.search(text);
        let mut most = 0;
        let mut items = l.wait(|e| {
            most = most.max(workers());
            if let Event::Results { search, items, .. } = e && *search == n && items.len() == 8 { Some(items.clone()) } else { None }
        });
        items.sort_by(|a, b| a.title.cmp(&b.title));
        assert_eq!(items[7].title, format!("{text}7"));
        assert!((1..=4).contains(&most.max(workers())), "{most}");
    }
    l.engine.closed();

    // Commands that hang fill their places. Then the next one says so.
    l.install("cmd", &("[[command]]\nname = 'hang'\n[[command]]\nname = 'show'\n".to_string() + web), &[("main.lua",
        &format!("command('hang', function() {hang} end) command('show', function(a) page.open {{ title = a[1], cards = {{}} }} end)"))]);
    l.text("plugin allow cmd");
    let all: Vec<i64> = (0..6).map(|_| l.engine.submit("hang").unwrap()).collect();
    becomes(6);
    assert!(l.error("hang").contains("too many plugins are busy"));
    assert_eq!(workers(), 6);
    all.into_iter().for_each(|id| l.engine.stop(id));
    becomes(0);

    // Pages leave two places for commands. The oldest one closes.
    let mut pages = vec![];
    for i in 0..5 {
        l.engine.submit(&format!("show {i}"));
        pages.push(l.wait(|e| if let Event::Page(p) = e { Some(p.id) } else { None }));
    }
    assert_eq!(l.wait(|e| if let Event::ClosePage { page, .. } = e { Some(*page) } else { None }), pages[0]);
    becomes(4);
}
