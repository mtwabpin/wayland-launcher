//! What all plugins may use together. One test alone in this program, because it counts processes.
mod common;
use common::{Launcher, folder, server, write};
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
    l.wait(|e| {
        matches!(e, Event::Entry(e) if e.state == State::Done && e.text() == "here" && matches!(e.source, Source::Plugin { .. }))
            .then_some(())
    });
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    for id in ["slow-a", "slow-b", "slow-c"] {
        l.text(&format!("plugin disable {id}"));
    }

    // Eight plugins that all search answer with four workers.
    l.engine.opened();
    for i in 0..8 {
        let lua = "search(function(t) return { { title = t .. settings.n, copy = t } } end)";
        l.install(
            &format!("s{i}"),
            &format!("[search]\nwhy = 'x'\n[[setting]]\nname = 'n'\ndefault = {i}\n[permissions.copy]\nwhy = 'x'\n"),
            &[("main.lua", lua)],
        );
        l.text(&format!("plugin allow s{i}"));
    }
    for text in ["one", "two", "three"] {
        let n = l.engine.search(text);
        let mut most = 0;
        let mut items = l.wait(|e| {
            most = most.max(workers());
            if let Event::Results { search, items, .. } = e
                && *search == n
                && items.len() == 8
            {
                Some(items.clone())
            } else {
                None
            }
        });
        items.sort_by(|a, b| a.title.cmp(&b.title));
        assert_eq!(items[7].title, format!("{text}7"));
        // They are counted when something arrives, and by then all of them may have ended. That counting works, `becomes(3)` has shown above.
        assert!(most.max(workers()) <= 4, "{most}");
    }
    l.engine.closed();

    // Commands that hang fill their places. Then the next one says so.
    l.install(
        "cmd",
        &("[[command]]\nname = 'hang'\n[[command]]\nname = 'show'\n".to_string() + web),
        &[(
            "main.lua",
            &format!("command('hang', function() {hang} end) command('show', function(a) page.open {{ title = a[1], cards = {{}} }} end)"),
        )],
    );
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
    let closed = |e: &Event| matches!(e, Event::ClosePage { page, .. } if *page == pages[0]);
    if !l.others.lock().unwrap().iter().any(closed) {
        l.wait(|e| closed(e).then_some(()));
    }
    becomes(4);
    l.text("plugin disable cmd");

    // A search plugin that never gets ready has one worker, and not one for each key. None is left when the window goes away.
    for i in 0..8 {
        l.text(&format!("plugin disable s{i}"));
    }
    l.install(
        "stuck",
        &("[search]\nwhy = 'x'\n".to_string() + web),
        &[("main.lua", &format!("{hang} search(function(t) return {{ t }} end)"))],
    );
    l.text("plugin allow stuck");
    l.engine.opened();
    let mut most = 0;
    for i in 1..=10 {
        l.engine.search(&"abcdefghij"[..i]);
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(5));
            most = most.max(workers());
        }
    }
    assert!((1..=2).contains(&most), "{most}");
    l.engine.closed();
    l.engine.search("");
    becomes(0);
    drop(l);
    large_answers(at);
}

/// What a plugin asks for costs its own memory and time, not the launcher's.
fn large_answers(at: std::net::SocketAddr) {
    let dir = folder();
    let lua = "command('text', function() for i = 1, 14 do pcall(out.text, string.rep('\\n', 280000)) end return 'done' end)
        command('objects', function() http.json('https://api.example.org/objects') end)
        command('fill', function() for i = 1, 4000 do store.set(i .. string.rep('k', 150), string.rep('v', 900)) end end)
        command('keys', function() while true do store.keys() end end)
        command('page', function()
          local cards = {}
          for i = 1, 50 do cards[i] = { shader = 'a.frag' } end
          while true do pcall(page.open, { title = 'x', cards = cards }) end
        end)";
    let toml: String = ["text", "objects", "fill", "keys", "page"].map(|c| format!("[[command]]\nname = '{c}'\n")).concat();
    let shader = format!("void mainImage{}", "/".repeat(1000 << 10));
    // It comes with the launcher, or it couldn't have shader cards.
    write(
        &dir.join("shipped/large"),
        "large",
        &(toml + "[permissions.internet]\nhosts = ['api.example.org']\nwhy = 'x'\n"),
        &[("main.lua", lua), ("a.frag", &shader)],
    );
    let l = Launcher::beside(Some(dir.join("shipped")), dir, Http::with_server(at), common::worker(), Duration::from_millis(500));
    l.text("plugin add large");
    l.text("plugin allow large");
    std::fs::write("/proc/self/clear_refs", "5").unwrap(); // Forgets the peak so far.
    let memory = |what: &str| {
        let s = std::fs::read_to_string("/proc/self/status").unwrap();
        s.lines().find_map(|l| l.strip_prefix(what)?.trim().strip_suffix(" kB")?.parse::<u64>().ok()).unwrap() >> 10
    };
    let before = memory("VmHWM:");
    let peak = || memory("VmHWM:") - before;
    l.run("text");
    assert!(peak() < 150, "text: {} MB", peak());
    l.run("objects");
    assert!(peak() < 150, "objects: {} MB", peak());
    for _ in 0..3 {
        l.run("fill"); // It may take longer than one run has.
    }
    for line in ["keys", "page"] {
        assert!(l.error(line).contains("longer than 500 ms"), "{line}");
        assert!(peak() < 150, "{line}: {} MB", peak());
    }
}
