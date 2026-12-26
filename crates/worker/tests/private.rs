//! A line that begins with a space leaves no trace on the disk, whatever a plugin does with it. The same steps without the space show that
//! the test looks in the right places.
mod common;
use common::{Launcher, Web, folder, wait};
use launcher_core::store::Store;
use launcher_core::{Event, Page, PageEvent, State};
use serde_json::json;
use std::sync::Arc;

const TOML: &str = "[search]\nprefix = 'look'\n[[command]]\nname = 'look'\n";
const MORE: &str = "[permissions]\ninternet = { hosts = ['web.example.org'], why = 'x' }\n";
const MAIN: &str = "
command('look', function(args)
  local word = args[1]
  if args[2] == 'fail' then error(word .. '-command') end
  http.get('https://web.example.org/' .. word .. '-web', { cache = '1h' })
  out.list({ { title = 'again', run = { 'look', word .. '-row' } }, { title = 'data', data = word .. '-data' }, { title = 'fail', data = word .. '-fail' } })
  if args[2] == 'page' then
    page.open { title = 'Look', cards = { { text = 'x' } }, on = { key = function(k) if k == 's' then log(word .. '-said') else error(word .. '-page') end end } }
  end
end)
on('activate', function(data) if data:find('fail') then error(data) end out.text(data) end)
search(function(text)
  log(text .. '-searched')
  pcall(http.get, 'https://web.example.org/' .. text .. '-typed', { cache = '1h' })
  if text:find('bad') then error(text .. '-broke') end
  return { { title = 'found', run = { 'look', text .. '-found' } } }
end)";

/// Which of the words are in the history, in the log and in the database of the plugins.
fn kept(space: &str) -> Vec<String> {
    let (_web, http) = Web::start("ok");
    let l = Launcher::bare(folder(), http);
    l.install("look", TOML, &[("main.lua", MAIN)]);
    l.text("plugin allow look");
    l.install("look", &format!("{TOML}{MORE}"), &[("main.lua", MAIN)]);
    let page = || -> Arc<Page> { l.wait(|e| if let Event::Page(p) = e { Some(p.clone()) } else { None }) };
    let done = |input: &str| {
        l.wait(|e| match e {
            Event::Entry(e) if e.input == input && e.state != State::Running => Some(e.clone()),
            _ => None,
        })
    };
    // It wants more now, so it asks first, and then the line runs.
    l.engine.submit(&format!("{space}look xyzzy")).unwrap();
    let values = [("search".to_string(), json!(true)), ("internet".into(), json!(true))].into();
    let question = page();
    assert!(matches!(done("look xyzzy").state, State::Failed(_)));
    l.engine.page_event(&question, PageEvent::Submit { card: "permissions".into(), values });
    let list = done("look xyzzy");
    let rows = list.blocks.iter().find_map(|b| if let launcher_core::Block::List(rows) = b { Some(rows.clone()) } else { None }).unwrap();
    l.activate(&rows[0]);
    done("look xyzzy-row");
    l.activate(&rows[1]);
    done("Look");
    l.activate(&rows[2]);
    l.wait(|e| matches!(e, Event::Entry(e) if matches!(&e.state, State::Failed(t) if t.contains("xyzzy-fail"))).then_some(()));
    l.error(&format!("{space}look xyzzy fail"));
    l.engine.submit(&format!("{space}look xyzzy page")).unwrap();
    let p = page();
    l.engine.page_event(&p, PageEvent::Key("s".into()));
    done("Look");
    l.engine.page_event(&p, PageEvent::Key("f".into()));
    let p = l.wait(|e| {
        if let Event::Page(p) = e
            && p.cards.len() == 2
        {
            Some(p.clone())
        } else {
            None
        }
    });
    l.engine.page_event(&p, PageEvent::Closed);
    l.engine.opened();
    let found = l.search(&format!("{space}look xyzzy")).into_iter().find(|i| i.title == "found").unwrap();
    l.activate(&found);
    done("look xyzzy-found");
    wait("something still runs", || l.engine.running().is_empty());

    on_the_disk(&l)
}

fn on_the_disk(l: &Launcher) -> Vec<String> {
    let log: String = l.log.load(None, 10_000).iter().map(|e| format!("{} {} {:?}\n", e.input, e.text(), e.state)).collect();
    let disk: String = std::fs::read_dir(l.dir.join("launcher"))
        .unwrap()
        .flatten()
        .filter_map(|f| std::fs::read(f.path()).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .collect();
    let mut all: Vec<String> = l.log.history(10_000).iter().map(|h| format!("history: {h}")).filter(|h| h.contains("xyzzy")).collect();
    let words = |text: &str| -> std::collections::BTreeSet<String> {
        text.match_indices("xyzzy").map(|(i, _)| text[i..].chars().take_while(|c| c.is_ascii_lowercase() || *c == '-').collect()).collect()
    };
    all.extend(words(&log).into_iter().map(|w| format!("log: {w}")));
    all.extend(words(&disk).into_iter().map(|w| format!("plugins: {w}")));
    all.sort();
    all
}

/// The “@” that makes a password of it comes last. Until then plugins would see it letter by letter.
#[test]
fn a_password_while_it_is_typed() {
    let l = Launcher::bare(folder(), Web::start("ok").1);
    let main = "search(function(text) store.add('seen', text) return { { title = text, copy = text } } end)";
    let more = "[permissions.copy]\nwhy = 'x'\n";
    l.install("all", &format!("[search]\nwhy = 'x'\n{more}"), &[("main.lua", main)]);
    l.install("some", &format!("[search]\nprefix = 'look'\n{more}"), &[("main.lua", main)]);
    ["all", "some"].iter().for_each(|id| drop(l.text(&format!("plugin allow {id}"))));
    l.engine.opened();
    let lines =
        ["https://ada:plover@a.example/", "look https://ada:plover@a.example", "look made0up1made2up3made4", "http://localhost:8080/x"];
    for line in lines {
        for i in 1..=line.len() {
            let n = l.engine.search(&line[..i]);
            l.wait(|e| matches!(e, Event::Results { search, whole: true, .. } if *search == n).then_some(()));
        }
    }
    let db = rusqlite::Connection::open(l.dir.join("launcher/plugins.sqlite")).unwrap();
    let mut seen = db.prepare("SELECT value FROM store WHERE key LIKE 'seen/%'").unwrap();
    let seen = seen.query_map([], |r| r.get::<_, String>(0)).unwrap();
    let seen: Vec<String> = seen.map(|text| serde_json::from_str(&text.unwrap()).unwrap()).collect();
    let has = |text: &str| seen.iter().any(|s| s == text);
    for text in ["https://ada:", "look https://ada:", "http://localhost:8080/x", "made0up1made2up3made4"] {
        assert!(has(text), "{text}: {seen:?}");
    }
    assert!(!seen.iter().any(|s| s.contains("ada:p")), "{seen:?}");
}

#[test]
fn nothing_of_a_private_line_stays() {
    let all = kept("");
    println!("{all:#?}");
    for place in [
        "history: look xyzzy", "log: xyzzy", "log: xyzzy-row", "log: xyzzy-data", "log: xyzzy-fail", "log: xyzzy-command",
        "log: xyzzy-said", "log: xyzzy-found", "plugins: xyzzy-command", "plugins: xyzzy-web", "plugins: xyzzy-page",
        "plugins: xyzzy-searched",
    ] {
        assert!(all.iter().any(|a| a == place), "this test doesn't see {place}: {all:?}");
    }
    assert_eq!(kept(" "), Vec::<String>::new());
}

/// The text of a search isn't anybody's line yet. Only what the plugin writes down itself reaches the disk.
#[test]
fn nothing_that_is_only_typed_stays() {
    let (web, http) = Web::start("ok");
    let l = Launcher::bare(folder(), http);
    l.install("look", &format!("{TOML}{MORE}"), &[("main.lua", MAIN)]);
    l.text("plugin allow look");
    l.engine.opened();
    for _ in 0..3 {
        l.search("look xyzzy");
    }
    assert_eq!(web.count("/xyzzy-typed"), 1); // Kept in memory, or every key would ask the web again.
    let failed = |times: usize| {
        l.wait(|e| matches!(e, Event::Entry(e) if matches!(&e.state, State::Failed(t) if t.contains("xyzzy-bad-broke") && t.contains("5 times") == (times == 5))).then_some(()))
    };
    for times in 1..=5 {
        l.engine.search("look xyzzy-bad");
        if times == 1 || times == 5 {
            failed(times); // The window does say why.
        }
        wait("a failure isn't noted", || l.text("plugin log look").matches("it stopped with an error").count() == times);
    }
    assert!(l.text("plugin").contains("paused"));
    let all = on_the_disk(&l);
    assert!(all.iter().all(|a| a.contains("-searched")) && all.contains(&"plugins: xyzzy-bad-searched".into()), "{all:?}");
}
