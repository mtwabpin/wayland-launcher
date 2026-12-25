//! Timers, events, saving, and what happens to a plugin that keeps failing.
mod common;
use common::{Launcher, Web, folder, wait, write};
use launcher_core::config::Config;
use launcher_core::{Entry, Event, Source, State};
use launcher_plugins::Http;
use launcher_plugins::testing::{Limit, alone};
use std::sync::atomic::Ordering::SeqCst;
use std::time::{Duration, Instant};

/// The next finished entry that a plugin made by itself.
fn by_itself(l: &Launcher) -> (String, Entry) {
    l.wait(|e| match e {
        Event::Entry(e) if e.state != State::Running => match &e.source {
            Source::Plugin { why, .. } => Some((why.clone(), Entry::clone(e))),
            _ => None,
        },
        _ => None,
    })
}
/// Nothing of a plugin shows up for a while.
fn quiet(l: &Launcher) {
    std::thread::sleep(Duration::from_millis(300));
    while let Ok(e) = l.events.try_recv() {
        assert!(!matches!(&e, Event::Entry(e) if e.source != Source::User), "{e:?}");
    }
}

fn until(mut done: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "it never happened");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn timers_and_events() {
    let dir = folder();
    let toml = "events = ['start', 'opened', 'closed']\n[[timer]]\nname = 'fetch'\nevery = '30m'\n[[timer]]\nname = 'morning'\nat = '08:00'\n[[command]]\nname = 'seen'\n";
    let lua = "timer('fetch', function() store.set('fetched', (store.get('fetched') or 0) + 1) log('fetched') end)
        timer('morning', function() log('too early') end)
        on('opened', function() log('hello') end)
        on('closed', function() store.set('closed', true) end)
        on('start', function() store.set('started', true) end)
        command('seen', function() return tostring(store.get('fetched')) .. tostring(store.get('started')) .. tostring(store.get('closed')) end)";
    let l = Launcher::new(dir.clone(), Http::default());
    l.install("clock", toml, &[("main.lua", lua)]);
    quiet(&l); // Not before the user agreed.
    l.text("plugin allow clock");
    let (why, e) = by_itself(&l);
    assert_eq!((why.as_str(), e.text().as_str(), e.input.as_str()), ("every 30 min", "fetched", "Clock"));
    l.engine.opened();
    assert_eq!(by_itself(&l).1.text(), "hello");
    l.engine.closed();
    quiet(&l); // An event that writes nothing makes no entry.
    assert_eq!(l.text("seen"), "1niltrue");

    // After a restart the timer isn't due yet.
    let second = Launcher::new(dir.clone(), Http::default());
    quiet(&second);
    assert_eq!(second.text("seen"), "1truetrue");
    second.text("plugin disable clock");
    second.engine.opened();
    quiet(&second);
}

#[test]
fn a_plugin_that_keeps_failing_is_paused() {
    let l = Launcher::new(folder(), Http::default());
    let bad = "on('opened', function() error('boom') end) command('fine', function() return 'fine' end)";
    l.install("bad", "events = ['opened']\n[[command]]\nname = 'fine'\n", &[("main.lua", bad)]);
    l.text("plugin allow bad");
    // An event that comes while the last one is still busy is dropped, so wait for each.
    let failed = |times: usize| until(|| l.text("plugin log bad").matches("the window opens: Bad: main.lua:1: boom").count() == times);
    l.engine.opened();
    let (why, e) = by_itself(&l);
    assert!(why == "the window opens" && matches!(&e.state, State::Failed(t) if t == "Bad: main.lua:1: boom"), "{e:?}");
    failed(1);
    l.others.lock().unwrap().clear();
    for times in 2..=4 {
        std::thread::sleep(Duration::from_millis(50));
        l.engine.opened();
        failed(times);
    }
    // Said once. The rest is in its own log.
    assert!(!l.others.lock().unwrap().iter().any(|e| matches!(e, Event::Entry(e) if e.source != Source::User)));
    std::thread::sleep(Duration::from_millis(50));
    l.engine.opened();
    assert!(matches!(by_itself(&l).1.state, State::Failed(t) if t.contains("failed 5 times in a row and is paused")));
    l.engine.opened();
    quiet(&l);
    assert!(l.error("fine").contains("plugin enable bad"));
    failed(5);
    // Saving a better one starts it again.
    let main = l.dir.join("launcher/plugins/bad/main.lua");
    std::fs::write(&main, "on('opened', function() log('better') end) command('fine', function() return 'fine' end)").unwrap();
    until(|| !l.text("plugin").contains("paused"));
    l.engine.opened();
    assert_eq!(by_itself(&l).1.text(), "better");
    assert_eq!(l.text("fine"), "fine");
}

#[test]
fn saving() {
    let l = Launcher::new(folder(), Http::default());
    // Somewhere else, as a developer has it.
    let away = l.dir.join("away");
    l.text(&format!("plugin new work {}", away.display()));
    std::thread::sleep(Duration::from_millis(300));
    assert!(l.text("work").starts_with("Hello you!"));
    std::fs::write(away.join("main.lua"), "command('work', function() return 'new' end)\nx.y = 1").unwrap();
    let (why, e) = by_itself(&l);
    assert!(why == "it was saved" && matches!(&e.state, State::Failed(t) if t.starts_with("Work: main.lua:2:")), "{e:?}");
    std::fs::write(away.join("main.lua"), "command('work', function() return 'new' end)\ncommand('more', function() exec('sleep', { 10 }) end)").unwrap();
    quiet(&l);
    assert_eq!(l.text("work"), "new");
    // Editors save beside the file and rename it. A new command is there at once.
    let toml = std::fs::read_to_string(away.join("plugin.toml")).unwrap();
    let save = |text: &str| {
        std::fs::write(away.join(".plugin.toml.tmp"), text).unwrap();
        std::fs::rename(away.join(".plugin.toml.tmp"), away.join("plugin.toml")).unwrap();
    };
    save(&toml.replace("[[command]]", "[[comand]]"));
    assert!(by_itself(&l).1.text().contains("Work can't be used: plugin.toml, line 8: “comand” isn't known here"));
    let more = toml.clone() + "[[command]]\nname = 'more'\n[permissions.exec]\nprograms = ['sleep']\nwhy = 'x'\n";
    save(&more);
    std::thread::sleep(Duration::from_millis(300));
    assert!(l.error("more").contains("needs your permission"));
    l.text("plugin allow work exec");

    // What runs is stopped when it is switched off, and when its plugin.toml changes.
    for (stop, change) in [("plugin disable work", false), ("plugin enable work", true)] {
        let id = l.engine.submit("more").unwrap();
        std::thread::sleep(Duration::from_millis(100));
        if change {
            save(&(more.clone() + "# changed\n[[setting]]\nname = 'x'\ndefault = 1\n"));
        } else {
            l.engine.submit(stop);
        }
        let e = l.finished(id);
        // It may just have asked for its program, which was refused then.
        assert!(matches!(&e.state, State::Failed(t) if t.contains("was stopped, because") || t.contains("switched off")), "{e:?}");
        l.text("plugin enable work");
    }

    // A plugin that somebody copies into the folder is there, and asks.
    write(&l.dir.join("launcher/plugins/copied"), "copied", "[[command]]\nname = 'copied'\n", &[("main.js", "command('copied', () => 'yes')")]);
    std::thread::sleep(Duration::from_millis(400));
    assert!(l.asks("copied") && l.error("copied").contains("needs your permission first"));
}

/// The setting `plugins` is switched off while plugins are at work.
#[test]
fn switched_off_while_running() {
    let l = Launcher::new(folder(), Http::default());
    let lua = "command('spin', function() while true do end end) on('opened', function() log('hello') end) command('fine', function() return 'fine' end)";
    l.install("busy", "events = ['opened']\n[search]\nprefix = 'b'\n[[command]]\nname = 'spin'\n[[command]]\nname = 'fine'\n", &[("main.lua", lua)]);
    l.text("plugin allow busy");
    assert_eq!(l.text("fine"), "fine");
    let spin = l.engine.submit("spin").unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let start = std::time::Instant::now();
    l.engine.set_config(Config { plugins: false, ..Config::default() });
    l.finished(spin);
    assert!(start.elapsed() < Duration::from_secs(2), "it went on for {:?}", start.elapsed());
    assert!(matches!(l.run("fine").state, State::Failed(_)));
    for line in ["plugin", "plugin allow busy", "plugin reload", "plugin new other"] {
        assert_eq!(l.error(line), launcher_plugins::OFF);
    }
    l.engine.opened();
    quiet(&l);
    for text in ["busy", "b x", "weather"] {
        let n = l.engine.search(text);
        assert!(l.wait(|e| if let Event::Results { search, items, .. } = e && *search == n { Some(items.is_empty()) } else { None }));
    }
    // And on again.
    l.engine.set_config(Config::default());
    assert_eq!(l.text("fine"), "fine");
}

/// Nothing can be saved, not even when a timer ran last. It must not be due again at once.
#[test]
fn a_timer_on_a_full_disk() {
    if !alone("a_timer_on_a_full_disk") {
        return;
    }
    let (web, http) = Web::start("ok");
    let l = Launcher::new(folder(), http);
    let toml = "[[timer]]\nname = 'fetch'\nevery = '30m'\n[permissions.internet]\nhosts = ['api.example.org']\nwhy = 'x'\n";
    l.install("clock", toml, &[("main.lua", "timer('fetch', function() http.get('https://api.example.org/now') error('boom') end)")]);
    // The disk is full from the middle of the first run on.
    web.hold.store(true, SeqCst);
    l.text("plugin allow clock");
    wait("the timer never ran", || web.count("/now") == 1);
    let _full = Limit::full_disk();
    web.hold.store(false, SeqCst);
    assert!(matches!(by_itself(&l).1.state, State::Failed(t) if t.contains("boom")));
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(web.count("/now"), 1, "“every 30 min” ran again and again");
    quiet(&l);
    let error = l.error("plugin disable clock");
    assert!(error.starts_with("The plugin database: "), "the test itself doesn't work here: {error}");
}

/// Without room for another thread nothing can run. What was to run waits until there is some again.
#[test]
fn no_room_for_another_thread() {
    if !alone("no_room_for_another_thread") {
        return;
    }
    let l = Launcher::new(folder(), Http::default());
    let good = "on('opened', function() log('hello') end)";
    l.install("some", "events = ['opened']\n", &[("main.lua", good)]);
    l.text("plugin allow some");
    quiet(&l); // Its folder is followed from now on.
    let main = l.dir.join("launcher/plugins/some/main.lua");
    let none = Limit::no_threads();
    std::fs::write(&main, format!("{good}\nx.y = 1")).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    // It doesn't try without a pause meanwhile.
    let before = busy();
    std::thread::sleep(Duration::from_secs(1));
    assert!(busy() - before < Duration::from_millis(200), "{:?}", busy() - before);
    quiet(&l);
    drop(none);
    let start = Instant::now();
    let (why, e) = by_itself(&l);
    assert!(why == "it was saved" && matches!(&e.state, State::Failed(t) if t.starts_with("Some: main.lua:2:")), "{e:?}");
    assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    // And everything goes on as before.
    std::fs::write(&main, good).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    l.engine.opened();
    assert_eq!(by_itself(&l).1.text(), "hello");
}

/// The processor time that this process has used.
fn busy() -> Duration {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: it only writes to the struct that it is given.
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t) };
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}
