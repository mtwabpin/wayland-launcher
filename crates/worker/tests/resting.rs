//! A plugin that has used what it gets of the launcher, and has to wait: when its page closes, when it starts, and how it ends.
mod common;
use common::{Launcher, folder, wait};
use launcher_core::{Event, Page, PageEvent, State};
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
        assert!(e.text().contains("Slow has kept the launcher busy, and starts in about "), "{:?} {}", e.state, e.text());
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
