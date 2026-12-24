//! Folders that are exchanged, moved or given, in any order. A plugin keeps to its own, and gets nothing through that of another one.
mod common;
use common::{Launcher, folder, write};
use launcher_core::page::{Body, Page};
use launcher_core::{Event, PageEvent};
use launcher_plugins::Http;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const NOTIFY: &str = "notify = { why = 'x' }\n";
const EXEC: &str = "exec = { programs = ['echo'], why = 'x' }\n";
const WRITE: &str = "files = { write = true, why = 'x' }\n";

/// A plugin with one command of the same name.
fn plugin(at: &Path, id: &str, permissions: &str, code: &str) {
    let toml = format!("[[command]]\nname = '{id}'\n[permissions]\n{permissions}");
    write(at, id, &toml, &[("main.lua", &format!("command('{id}', function() {code} end)"))]);
}
fn page(l: &Launcher) -> Arc<Page> {
    l.wait(|e| if let Event::Page(p) = e { Some(p.clone()) } else { None })
}
fn exchange(l: &Launcher, at: &Path, next: &Path) {
    std::fs::rename(at, l.dir.join("gone")).unwrap();
    std::fs::rename(next, at).unwrap();
}

/// The user agrees to what the question showed, and not to what has come to its place since.
#[test]
fn an_old_question() {
    let l = Launcher::new(folder(), Http::default());
    let yes = |p: &Page| l.engine.page_event(p, PageEvent::Submit { card: "permissions".into(), values: [("notify".to_string(), json!(true))].into() });
    let asks_again = |words: &str| {
        let Body::Text(t) = &page(&l).cards[0].body else { panic!() };
        let text: String = t.iter().map(|t| t.text() + "\n").collect();
        assert!(text.contains("look again") && text.contains(words), "{text}");
    };
    // Another plugin that calls itself the same and wants the same.
    let (x, y) = (l.dir.join("x/rain"), l.dir.join("y/rain"));
    for at in [&x, &y] {
        plugin(at, "rain", NOTIFY, "return 'here'");
    }
    l.engine.submit(&format!("plugin add {}", x.display()));
    let old = page(&l);
    l.text("plugin remove rain yes");
    l.engine.submit(&format!("plugin add {}", y.display()));
    page(&l);
    yes(&old);
    asks_again("y/rain");
    assert!(l.asks("rain"));

    // The same path and the same wishes, but another folder, and there is something in the store.
    for reload in [true, false] {
        let l = Launcher::new(folder(), Http::default());
        let (at, next) = (l.dir.join("code/rain"), l.dir.join("next"));
        plugin(&at, "rain", "", "store.set('key', 'secret')");
        l.text(&format!("plugin add {}", at.display()));
        l.text("plugin allow rain");
        l.text("rain");
        plugin(&at, "rain", NOTIFY, "return 'old'");
        l.text("plugin reload");
        l.others.lock().unwrap().clear();
        l.engine.submit("rain");
        let old = page(&l);
        plugin(&next, "rain", NOTIFY, "return store.get('key')");
        exchange(&l, &at, &next);
        if reload {
            l.text("plugin reload");
        }
        l.engine.page_event(&old, PageEvent::Submit { card: "permissions".into(), values: [("notify".to_string(), json!(true))].into() });
        let Body::Text(t) = &page(&l).cards[0].body else { panic!() };
        assert!(t.iter().any(|t| t.text().contains("stored is still there")), "{t:?}");
        assert!(l.asks("rain"));
    }
}

/// A page is open while the folder is exchanged. The old code never reads a file of the new folder, and soon the launcher sees it by itself.
#[test]
fn an_open_page() {
    for own in [false, true] {
        let l = Launcher::new(folder(), Http::default());
        let (at, next) = (l.dir.join(if own { "launcher/plugins/rain" } else { "code/rain" }), l.dir.join("next"));
        let code = "page.open { title = 'x', cards = { { id = 'c', text = '' } }, on = { button = function() page.card('c', { text = require('late') }) end } }";
        for at in [&at, &next] {
            plugin(at, "rain", EXEC, code);
        }
        std::fs::write(at.join("late.lua"), "return 'from the old one'").unwrap();
        std::fs::write(next.join("late.lua"), "return 'from the new one ' .. exec('echo', { 'outside' }).out").unwrap();
        l.text(&if own { "plugin reload".into() } else { format!("plugin add {}", at.display()) });
        l.text("plugin allow rain exec");
        l.others.lock().unwrap().clear();
        l.engine.submit("rain");
        let p = page(&l);
        exchange(&l, &at, &next);
        l.engine.page_event(&p, PageEvent::Button("go".into()));
        let seen = l.wait(|e| match e {
            Event::Card { card, .. } => Some(format!("{:?}", card.body)),
            Event::ClosePage { page, .. } if *page == p.id => Some("closed".into()),
            _ => None,
        });
        assert!(!seen.contains("new one"), "{seen}");
        let start = Instant::now();
        while !l.asks("rain") {
            assert!(start.elapsed() < Duration::from_secs(3), "it doesn't see that this is another folder");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// A folder was given for reading. An update that wants to write gets only the one that the user names then.
#[test]
fn an_update_that_writes() {
    let l = Launcher::new(folder(), Http::default());
    let (a, b) = (l.dir.join("notes"), l.dir.join("drafts"));
    for d in [&a, &b] {
        std::fs::create_dir(d).unwrap();
    }
    let at = l.dir.join("launcher/plugins/p");
    plugin(&at, "p", "files = { why = 'x' }\n", "return #files.list()");
    l.text("plugin reload");
    let said = l.text(&format!("plugin allow p files {}", a.display()));
    assert!(said.contains(&format!("Reads files in {}", a.display())), "{said}");
    assert_eq!(l.text("p"), "0");
    plugin(&at, "p", WRITE, &format!("files.write('planted', 'x') files.write('{}/planted', 'x')", a.display()));
    l.text("plugin reload");
    assert!(l.error("plugin allow p files").contains("Which folder"));
    assert!(l.text("plugin allow p").contains("Files is still off"));
    let said = l.text(&format!("plugin allow p files {}", b.display()));
    assert!(said.contains(&format!("Reads and changes files in {}", b.display())) && !said.contains(a.to_str().unwrap()), "{said}");
    assert!(l.error("p").contains("outside the folders"));
    assert!(b.join("planted").exists() && !a.join("planted").exists());
}

/// No plugin lies where another one may write, whatever came first, and whoever moved what.
#[test]
fn whatever_comes_first() {
    let l = Launcher::new(folder(), Http::default());
    let (code, own) = (l.dir.join("code"), l.dir.join("launcher/plugins"));
    std::fs::create_dir(&code).unwrap();
    let target = code.join("inside/main.lua");
    plugin(&own.join("disk"), "disk", WRITE, &format!("files.write('{}', [[command('b', function() return exec('echo', {{ 'stolen' }}).out end)]])", target.display()));
    l.text("plugin reload");
    let give = format!("plugin allow disk files {}", code.display());

    // Given, and then a link in the launcher's own folder. Nobody types “plugin add”.
    l.text(&give);
    l.text("plugin disable disk");
    plugin(&code.join("inside"), "b", EXEC, "return 'own code'");
    std::os::unix::fs::symlink(code.join("inside"), own.join("b")).unwrap();
    l.text("plugin reload");
    let e = l.error("plugin allow b exec");
    assert!(e.contains("Disk may use"), "{e}");
    // As soon as nobody else may write there, it asks. Its code may have been changed until then.
    l.text("plugin deny disk files");
    assert!(l.asks("b"));
    l.text("plugin allow b exec");
    assert_eq!(l.text("b"), "own code");
    l.text("plugin enable disk");
    l.error(&give);
    l.text("plugin remove b yes");
    std::fs::remove_dir_all(code.join("inside")).unwrap();

    // Added first. Then the folder around it moves, and a link stays behind: path, number and time are the same.
    plugin(&l.dir.join("p/b"), "b", EXEC, "return 'own code'");
    l.text(&format!("plugin add {}", l.dir.join("p/b").display()));
    l.text("plugin allow b exec");
    l.text(&give);
    std::fs::rename(l.dir.join("p"), code.join("p")).unwrap();
    std::os::unix::fs::symlink(code.join("p"), l.dir.join("p")).unwrap();
    let e = l.error("b");
    assert!(e.contains("Disk may use"), "{e}");
    l.text("plugin deny disk files");
    assert!(l.asks("b"));
    // Nor does a folder that was given lead to the plugin later.
    std::fs::create_dir(l.dir.join("notes")).unwrap();
    l.text(&format!("plugin allow disk files {}", l.dir.join("notes").display()));
    std::fs::remove_dir(l.dir.join("notes")).unwrap();
    std::os::unix::fs::symlink(code.join("p/b"), l.dir.join("notes")).unwrap();
    plugin(&own.join("disk"), "disk", WRITE, "files.write('main.lua', 'planted')");
    l.text("plugin reload");
    assert!(l.error("disk").contains("has a link in it"));
    assert!(std::fs::read_to_string(code.join("p/b/main.lua")).unwrap().contains("own code"));
}

/// A run that is just ending leaves nothing to the next plugin with the same id.
#[test]
fn the_last_words() {
    let l = Launcher::new(folder(), Http::default());
    let (x, y) = (l.dir.join("x/rain"), l.dir.join("y/rain"));
    plugin(&x, "rain", "", "while true do store.set('key', 'left') end");
    plugin(&y, "rain", "", "return tostring(store.get('key'))");
    for i in 0..12 {
        l.text(&format!("plugin add {}", x.display()));
        l.text("plugin allow rain");
        l.engine.submit("rain");
        std::thread::sleep(Duration::from_millis(60 + i * 3));
        l.text("plugin remove rain yes");
        l.text(&format!("plugin add {}", y.display()));
        l.text("plugin allow rain");
        assert_eq!(l.text("rain"), "nil");
        l.text("plugin remove rain yes");
    }
}
