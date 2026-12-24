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
search(function(text) log(text .. '-searched') return { { title = 'found', run = { 'look', text .. '-found' } } } end)";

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
    let p = l.wait(|e| if let Event::Page(p) = e && p.cards.len() == 2 { Some(p.clone()) } else { None });
    l.engine.page_event(&p, PageEvent::Closed);
    l.engine.opened();
    let found = l.search(&format!("{space}look xyzzy")).into_iter().find(|i| i.title == "found").unwrap();
    l.activate(&found);
    done("look xyzzy-found");
    wait("something still runs", || l.engine.running().is_empty());

    let log: String = l.log.load(None, 100).iter().map(|e| format!("{} {} {:?}\n", e.input, e.text(), e.state)).collect();
    let disk: String = std::fs::read_dir(l.dir.join("launcher")).unwrap().flatten().filter_map(|f| std::fs::read(f.path()).ok()).map(|b| String::from_utf8_lossy(&b).into_owned()).collect();
    let mut all: Vec<String> = l.log.history(100).iter().map(|h| format!("history: {h}")).filter(|h| h.contains("xyzzy")).collect();
    let words = |text: &str| -> std::collections::BTreeSet<String> {
        text.match_indices("xyzzy").map(|(i, _)| text[i..].chars().take_while(|c| c.is_ascii_lowercase() || *c == '-').collect()).collect()
    };
    all.extend(words(&log).into_iter().map(|w| format!("log: {w}")));
    all.extend(words(&disk).into_iter().map(|w| format!("plugins: {w}")));
    all.sort();
    all
}

#[test]
fn nothing_of_a_private_line_stays() {
    let all = kept("");
    println!("{all:#?}");
    for place in ["history: look xyzzy", "log: xyzzy", "log: xyzzy-row", "log: xyzzy-data", "log: xyzzy-fail", "log: xyzzy-command", "log: xyzzy-said", "log: xyzzy-found", "plugins: xyzzy-command", "plugins: xyzzy-web", "plugins: xyzzy-page", "plugins: xyzzy-searched"] {
        assert!(all.iter().any(|a| a == place), "this test doesn't see {place}: {all:?}");
    }
    assert_eq!(kept(" "), Vec::<String>::new());
}
