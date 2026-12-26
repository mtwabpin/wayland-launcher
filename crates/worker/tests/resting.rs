//! A plugin that has used what it gets of the launcher, and has to wait: when its page closes, when it starts, how it ends, and in the background.
mod common;
use common::{Launcher, folder, wait};
use launcher_core::{Entry, Event, Page, PageEvent, State};
use launcher_plugins::Http;
use std::time::{Duration, Instant};

/// `burn` uses a tenth of what a plugin may use at once, and `get()` about a millisecond of it.
const BURN: &str = "command('burn', function() for i = 1, 170 do status('n ' .. i) end end)
    if not store.get('big') then store.set('big', string.rep('x', 400000)) end
    function get() store.get('big') end
    function open(tick, closed) page.open { title = 'Slow', every = 0.03, cards = { { stat = 1 } }, on = { tick = tick, closed = closed } } end\n";
const COMMANDS: &str = "[[command]]\nname = 'burn'\n[[command]]\nname = 'slow'\n[[command]]\nname = 'read'\n";

/// With a plugin that has nothing left, and another one that nobody has asked for anything.
fn launcher(slow: &str) -> Launcher {
    let l = Launcher::new(folder(), Http::default());
    l.install("slow", COMMANDS, &[("main.lua", &format!("{BURN}{slow}"))]);
    l.install("hello", "[[command]]\nname = 'hello'\n", &[("main.lua", "command('hello', function() return 'hello' end)")]);
    ["slow", "hello"].iter().for_each(|id| drop(l.text(&format!("plugin allow {id}"))));
    l.engine.opened();
    for _ in 0..10 {
        l.text("burn");
    }
    l
}
fn page(l: &Launcher) -> Page {
    l.engine.submit("slow").unwrap();
    l.wait(|e| if let Event::Page(p) = e { Some(Page::clone(p)) } else { None })
}
fn close(l: &Launcher, page: &Page) -> Instant {
    l.engine.page_event(page, PageEvent::Closed);
    Instant::now()
}

/// The user closes a page while its plugin waits. What it still does it may do at once, and what it wants to keep it keeps.
#[test]
fn a_closed_page_is_soon_over() {
    let l = launcher(
        "command('slow', function() local n = 0
           open(function() for _ = 1, 800 do get() end n = n + 1 end, function() store.set('kept', 'what was typed') end) end)
         command('read', function() return store.get('kept') end)",
    );
    let p = page(&l);
    std::thread::sleep(Duration::from_millis(500));
    let closed = close(&l, &p);
    wait("the page of a plugin that waits", || l.plugins.busy() == 0);
    assert!(closed.elapsed() < Duration::from_secs(5), "{:?}", closed.elapsed());
    assert!(l.text("read").ends_with("what was typed"));
}

/// One that never comes to an end. Another plugin works meanwhile, however often the user tries this one again.
#[test]
fn a_closed_page_does_not_go_on() {
    let l = launcher("command('slow', function() open(function() while true do get() end end) end) command('read', function() end)");
    let p = page(&l);
    std::thread::sleep(Duration::from_millis(500));
    let closed = close(&l, &p);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(l.plugins.busy(), 1, "it has a little time");
    wait("the page of a plugin without an end", || l.plugins.busy() == 0);
    assert!(closed.elapsed() < Duration::from_secs(8), "{:?}", closed.elapsed());
    assert!(l.text("plugin log slow").contains("Slow was stopped 3 s after its page was closed"), "{}", l.text("plugin log slow"));

    // What it has used since is counted. Nothing that waits for its start has one of the places.
    let tries: Vec<i64> = (0..8).map(|_| l.engine.submit("slow").unwrap()).collect();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!((l.text("hello").as_str(), l.plugins.busy()), ("hello", 0));
    for id in tries {
        l.engine.stop(id);
        let e = l.finished(id);
        assert!(e.text().contains("Slow has kept the launcher busy, and starts "), "{:?} {}", e.state, e.text());
    }
}

/// The same with a page that a command has opened which still runs.
#[test]
fn a_command_whose_page_is_closed() {
    let l = launcher("command('slow', function() open() while true do get() end end) command('read', function() end)");
    let id = l.engine.submit("slow").unwrap();
    let p = l.wait(|e| if let Event::Page(p) = e { Some(Page::clone(p)) } else { None });
    let closed = close(&l, &p);
    let e = l.finished(id);
    assert!(matches!(&e.state, State::Failed(why) if why.contains("Slow was stopped 3 s after its page was closed")), "{:?}", e.state);
    assert!(closed.elapsed() < Duration::from_secs(8), "{:?}", closed.elapsed());
    wait("the place of the command", || l.plugins.busy() == 0);
}

/// The user presses Enter again and again, because nothing seems to happen. One after the other gets its turn, and other plugins theirs at once.
#[test]
fn the_same_command_again() {
    let l =
        launcher("command('slow', function() for i = 1, 40 do status('n ' .. i) end return 'done' end) command('read', function() end)");
    let ids: Vec<i64> = (0..5).map(|_| l.engine.submit("slow").unwrap()).collect();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        assert!(l.plugins.busy() <= 1, "{}", l.plugins.busy());
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(l.text("hello"), "hello");
    // One that waits can be stopped, and the others don't notice.
    l.engine.stop(ids[2]);
    let e = l.finished(ids[2]);
    assert_eq!(
        (&e.state, e.text().as_str()),
        (&State::Stopped, "Slow has kept the launcher busy, and starts when its command before this one is done")
    );
    assert!(start.elapsed() < Duration::from_secs(4), "{:?}", start.elapsed());
    for i in [0, 1, 3, 4] {
        // It may have ended while this waited for another one.
        let ended = |e: &Event| {
            if let Event::Entry(e) = e { Some(Entry::clone(e)).filter(|e| e.id == ids[i] && e.state != State::Running) } else { None }
        };
        let before = l.others.lock().unwrap().iter().find_map(ended);
        let e = before.unwrap_or_else(|| l.finished(ids[i]));
        assert!(e.state == State::Done && e.text().ends_with("done"), "{i}: {:?} {}", e.state, e.text());
        assert!(l.plugins.busy() <= 1);
    }
}

/// A page that is open and does nothing isn't a command at work: the others don't wait until the user closes it.
#[test]
fn a_command_beside_an_open_page() {
    let l = launcher("command('slow', function() open() end) command('read', function() return 'read' end)");
    let pages = [page(&l), page(&l)];
    let start = Instant::now();
    assert_eq!((l.text("read").as_str(), l.plugins.busy()), ("read", 2));
    assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
    for p in &pages {
        close(&l, p);
    }
    wait("their places", || l.plugins.busy() == 0);
}

/// Every other way to end one that waits: its entry is stopped, it is switched off, it goes away.
#[test]
fn the_other_ways_to_end() {
    let l = launcher("command('slow', function() log('on') while true do get() end end) command('read', function() end)");
    for way in ["stop", "plugin disable slow", "plugin remove slow yes"] {
        let id = l.engine.submit("slow").unwrap();
        wait("a command that waits", || l.plugins.busy() == 1);
        std::thread::sleep(Duration::from_millis(300));
        let start = Instant::now();
        match way {
            "stop" => l.engine.stop(id),
            line => drop(l.text(line)),
        }
        wait("its place", || l.plugins.busy() == 0);
        assert!(start.elapsed() < Duration::from_secs(3), "{way}: {:?}", start.elapsed());
        if way.contains("disable") {
            l.text("plugin enable slow");
        }
    }
}

/// What plugins have written into the log by themselves until then.
fn entries(l: &Launcher, time: Duration) -> Vec<String> {
    std::thread::sleep(time);
    let others: Vec<Event> = l.others.lock().unwrap().drain(..).collect();
    let all = others.into_iter().chain(std::iter::from_fn(|| l.events.try_recv().ok()));
    let done = |e: &Event| if let Event::Entry(e) = e { Some(e.text()).filter(|_| e.state != State::Running) } else { None };
    all.filter_map(|e| done(&e)).filter(|t| t.ends_with("heard it")).collect()
}

/// In the background it waits for its start without one of the few places, and others go first. However often the same thing happens meanwhile, it
/// is one run. And it goes when the plugin is switched off.
#[test]
fn events_wait_for_their_turn() {
    let slow = "local function some() for i = 1, 60 do status('n ' .. i) end end
        command('slow', function() open(some, some) end) command('read', function() end) on('opened', function() log('slow heard it') end)";
    let l = Launcher::new(folder(), Http::default());
    l.install("slow", &format!("events = ['opened']\n{COMMANDS}"), &[("main.lua", &format!("{BURN}{slow}"))]);
    l.install("hello", "events = ['opened']\n", &[("main.lua", "on('opened', function() log('hello heard it') end)")]);
    ["slow", "hello"].iter().for_each(|id| drop(l.text(&format!("plugin allow {id}"))));
    l.engine.opened(); // A page has ticks only then.
    (0..10).for_each(|_| drop(l.text("burn")));
    for switched_off in [false, true] {
        let p = page(&l);
        std::thread::sleep(Duration::from_millis(700));
        // What it still does at once is counted: 0.18 to 0.36 s, for which it waits 4.5 s or longer.
        close(&l, &p);
        wait("the page", || l.plugins.busy() == 0);
        entries(&l, Duration::ZERO);
        for _ in 0..3 {
            l.engine.opened();
            std::thread::sleep(Duration::from_millis(300));
        }
        assert_eq!((entries(&l, Duration::from_millis(100)), l.plugins.busy_later()), (vec!["hello heard it".to_string(); 3], 0));
        if switched_off {
            l.text("plugin disable slow");
            l.text("plugin enable slow");
        }
        l.text("read"); // This waits as long.
        assert_eq!(entries(&l, Duration::from_millis(2500)), if switched_off { vec![] } else { vec!["slow heard it".to_string()] });
    }
}

/// Four plugins that take all places in the background and have to wait there. One that is honest comes soon, and each of them comes to an end.
#[test]
fn others_come_soon() {
    let l = Launcher::new(folder(), Http::default());
    let four = ["one", "two", "three", "four"];
    for id in four {
        let lua = "command('ID', function() schedule.at(time.now(), { name = 'n' }) end)
            on('schedule', function() while true do get() end end)";
        let commands = "[[command]]\nname = 'burnID'\n[[command]]\nname = 'ID'\n".replace("ID", id);
        let lua = (BURN.replace("'burn'", "'burnID'") + lua).replace("ID", id);
        l.install(id, &commands, &[("main.lua", &lua)]);
        l.text(&format!("plugin allow {id}"));
    }
    let honest = "command('plan', function() store.set('came', time.now()) schedule.at(time.now(), { name = 'h' }) end)
        on('schedule', function() log('late by ' .. time.now() - store.get('came')) end)";
    l.install("honest", "[[command]]\nname = 'plan'\n", &[("main.lua", honest)]);
    l.text("plugin allow honest");
    l.engine.opened();
    // With 0.4 s left nobody has to wait yet, and they start together.
    four.iter().for_each(|id| (0..9).for_each(|_| drop(l.text(&format!("burn{id}")))));
    four.iter().for_each(|id| assert!(l.engine.submit(id).is_some()));
    wait("runs that take all places", || l.plugins.busy_later() == 4);
    let start = Instant::now();
    l.engine.submit("plan").unwrap();
    l.wait(|e| if let Event::Entry(e) = e { e.text().contains("late by").then_some(()) } else { None });
    assert!(start.elapsed() < Duration::from_secs(4), "{:?}", start.elapsed());
    // Nobody waits for the others, so they have a little more time.
    wait("the end of all of them", || l.plugins.busy_later() == 0);
    assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
    let log: String = four.map(|id| l.text(&format!("plugin log {id}"))).concat();
    assert_eq!(log.matches("has kept the launcher busy for too long and was stopped").count(), 4, "{log}");
}
