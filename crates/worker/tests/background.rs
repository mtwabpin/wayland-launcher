//! Timers, events, saving, and what happens to a plugin that keeps failing.
mod common;
use common::{Launcher, Web, folder, wait, worker, write};
use launcher_core::config::Config;
use launcher_core::{Engine, Entry, Event, Source, State, Store};
use launcher_plugins::testing::{Limit, alone};
use launcher_plugins::{Http, Options, Plugins, User};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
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
    assert_eq!((why.as_str(), e.text().as_str(), e.input.as_str()), ("every 30 min", "fetched", "clock"));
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
    std::fs::write(
        away.join("main.lua"),
        "command('work', function() return 'new' end)\ncommand('more', function() exec('sleep', { 10 }) end)",
    )
    .unwrap();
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
    write(
        &l.dir.join("launcher/plugins/copied"),
        "copied",
        "[[command]]\nname = 'copied'\n",
        &[("main.js", "command('copied', () => 'yes')")],
    );
    std::thread::sleep(Duration::from_millis(400));
    assert!(l.asks("copied") && l.error("copied").contains("needs your permission first"));
}

/// The setting `plugins` is switched off while plugins are at work.
#[test]
fn switched_off_while_running() {
    let l = Launcher::new(folder(), Http::default());
    let lua = "command('spin', function() while true do end end) on('opened', function() log('hello') end) command('fine', function() return 'fine' end)";
    l.install(
        "busy",
        "events = ['opened']\n[search]\nprefix = 'b'\n[[command]]\nname = 'spin'\n[[command]]\nname = 'fine'\n",
        &[("main.lua", lua)],
    );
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
        assert!(l.wait(|e| {
            if let Event::Results { search, items, .. } = e
                && *search == n
            {
                Some(items.is_empty())
            } else {
                None
            }
        }));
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

/// A log that crashes as soon as the plugin “clock” writes to it.
#[derive(Default)]
struct Cracked(AtomicUsize);
impl Store for Cracked {
    fn save(&self, entry: &Entry) {
        if entry.input == "clock" {
            self.0.fetch_add(1, SeqCst);
            panic!("on purpose");
        }
    }
    fn load(&self, _: Option<i64>, _: usize) -> Vec<Entry> {
        vec![]
    }
    fn remove(&self, _: i64) {}
    fn clear(&self) {}
    fn typed(&self, _: &str) {}
    fn history(&self, _: usize) -> Vec<String> {
        vec![]
    }
    fn forget(&self, _: Option<&str>) {}
}

/// Something in the launcher itself crashes in the middle of a run. That was a run too.
#[test]
fn a_timer_that_crashes_the_launchers_part() {
    let dir = folder();
    let home = dir.join("launcher");
    let lua = "timer('fetch', function() log('x') end)";
    write(&home.join("plugins/clock"), "clock", "[[timer]]\nname = 'fetch'\nevery = '30m'\n", &[("main.lua", lua)]);
    let (http, work) = (Http::default(), Duration::from_secs(5));
    let options = Options {
        folder: home.join("plugins"),
        shipped: None,
        database: None,
        own: vec![],
        worker: worker(),
        http,
        work,
        ..Options::default()
    };
    let plugins = Arc::new(Plugins::of(User::new(|_| None, dir.join("etc")), options).unwrap());
    let log = Arc::new(Cracked::default());
    let (engine, _events) = Engine::new(Config::default(), log.clone(), vec![plugins]);
    engine.submit("plugin allow clock").unwrap();
    wait("the timer never ran", || log.0.load(SeqCst) > 0);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(log.0.load(SeqCst), 1, "“every 30 min” ran again and again");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The processor time that this process has used.
fn busy() -> Duration {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: it only writes to the struct that it is given.
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t) };
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

/// A page waits for a key and a worker for the next letter. Meanwhile no thread of the launcher wakes up, not even now and then.
#[test]
fn nothing_wakes_up_while_plugins_wait() {
    if !alone("nothing_wakes_up_while_plugins_wait") {
        return;
    }
    let l = Launcher::new(folder(), Http::default());
    let lua = "command('w', function() page.open { title = 'x', on = { key = print } } end) search(function(t) return { t } end)";
    l.install("w", "[[command]]\nname = 'w'\n[search]\nprefix = 'w'\n", &[("main.lua", lua)]);
    l.text("plugin allow w");
    l.engine.opened();
    l.engine.submit("w").unwrap();
    l.wait(|e| matches!(e, Event::Page(_)).then_some(()));
    wait("no worker waits", || l.plugins.waits("w"));
    std::thread::sleep(Duration::from_secs(1));
    // Of each thread but this one, how often it has slept so far.
    let slept = || -> Vec<(String, String)> {
        let own = std::fs::read_link("/proc/thread-self").unwrap();
        let all = std::fs::read_dir("/proc/self/task").unwrap().flatten().filter(|t| Some(t.file_name().as_os_str()) != own.file_name());
        let count = |s: String| s.lines().find(|l| l.starts_with("voluntary_ctxt_switches")).unwrap().to_string();
        all.map(|t| (format!("{t:?}"), count(std::fs::read_to_string(t.path().join("status")).unwrap()))).collect()
    };
    let before = slept();
    assert!(before.len() > 3, "{before:?}");
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(slept(), before);
}

/// Nobody expects a page in the browser or something else in the clipboard when nobody has pressed anything.
#[test]
fn a_timer_opens_and_copies_nothing() {
    let l = Launcher::new(folder(), Http::default());
    let toml = "[[timer]]\nname = 'fetch'\nevery = '30m'\n[[command]]\nname = 'go'\n[permissions.open]\nwhy = 'x'\n[permissions.copy]\nwhy = 'x'\n";
    let lua = "local function both()
            local a, why = pcall(open, 'https://example.org/')
            return tostring(a) .. tostring(pcall(copy, 'x')) .. ' ' .. tostring(why)
        end
        timer('fetch', function() log(both()) end)
        command('go', both)";
    l.install("clock", toml, &[("main.lua", lua)]);
    l.text("plugin allow clock");
    let text = by_itself(&l).1.text();
    assert!(text.starts_with("falsefalse") && text.contains("only in what the user has started"), "{text}");
    assert!(l.text("go").starts_with("truetrue"));
}

/// Shared plugins of Kolahal come with drop-9: until then their header gives them nothing.
#[test]
fn a_folder_without_plugin_toml_is_no_plugin() {
    let dir = folder();
    let l = Launcher::new(dir.clone(), Http::default());
    let own = dir.join("launcher/plugins/tides");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("tides.lua"), "-- @title Tides\n-- @uses internet\nprint('low')").unwrap();
    l.run("plugin reload");
    for line in ["tides", "gui tides", "plugin allow tides"] {
        let e = l.run(line);
        assert!(matches!(e.state, State::Failed(_)), "{line}: {}", e.text());
    }
    assert!(!l.text("plugin").contains("Tides"), "{}", l.text("plugin"));
    // And nobody else is kept from using the name of a command that is for them.
    l.install("own", "[[command]]\nname = 'gui'\n", &[("main.lua", "command('gui', function() return 'mine' end)")]);
    l.text("plugin allow own");
    assert_eq!(l.text("gui"), "mine");
}
