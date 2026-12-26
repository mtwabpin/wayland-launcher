//! A plugin that comes back from a backup: its data and planned runs are the old ones, and its key isn't there until the user types it again.
mod common;
use common::{Launcher, Web, folder};
use launcher_core::saved::undo::Keep;
use launcher_core::{Event, Page, PageEvent, Provider};
use serde_json::json;
use std::sync::Arc;

const TOML: &str = "[[command]]\nname = 'go'\n[[command]]\nname = 'plan'\n[[command]]\nname = 'plans'\n\
    [[secret]]\nname = 'api'\nabout = 'From example.org/account'\nhost = 'api.example.org'\n\
    [permissions]\ninternet = { hosts = ['api.example.org'], why = 'x' }\n";
const CODE: &str = "
    command('go', function()
        local key = secrets.get('api')
        if not key then return 'none' end
        http.get('http://api.example.org/', { headers = { key = key } })
        return 'sent'
    end)
    command('plan', function(args) schedule.at(time.now() + (args[1] == 'old' and 3000 or 4000), { name = args[1] }) store.set('last', args[1]) end)
    command('plans', function()
        local all = {}
        for i, run in ipairs(schedule.list()) do all[i] = run.name end
        return table.concat(all, ' ') .. ', ' .. store.get('last')
    end)";
const KEY: &str = "hunter2hunter2";

/// The user types the key.
fn give(l: &Launcher) {
    l.engine.submit("plugin secret web");
    let page: Arc<Page> = l.wait(|e| if let Event::Page(p) = e { Some(p.clone()) } else { None });
    l.engine.page_event(&page, PageEvent::Submit { card: "keys".into(), values: [("api".into(), json!(KEY))].into() });
    l.wait(|e| matches!(e, Event::Entry(e) if e.text().contains("In your keyring now: ")).then_some(()));
}

#[test]
fn a_key_never_comes_back() {
    let (web, http) = Web::start("fine");
    let l = Launcher::bare(folder(), http);
    l.install("web", TOML, &[("main.lua", CODE)]);
    l.text("plugin allow web");
    give(&l);
    assert_eq!((l.text("go"), web.count("/")), ("sent".into(), 1));
    l.text("plan old");

    let backup = l.dir.join("backup");
    std::fs::create_dir(&backup).unwrap();
    l.plugins.save(&backup).unwrap();
    let data = std::fs::read_to_string(backup.join("web/data.json")).unwrap();
    assert!(data.contains("old") && !data.contains(KEY) && !data.contains("api.example.org"), "{data}");

    l.text("plan new");
    assert_eq!(l.text("plans"), "old new, new");
    l.plugins.restore(&backup, &["web".into()], &Keep::default()).unwrap();
    assert!(l.asks("web"));
    l.text("plugin allow web");
    assert_eq!((l.text("go"), l.text("plans")), ("none".into(), "old, old".into()));
    assert_eq!(web.count("/"), 1);
    // It is still in the keyring, and “forget” finds it there.
    assert_eq!(l.keyring.names("plugin:web").unwrap(), ["api@api.example.org"]);
    give(&l);
    assert_eq!((l.text("go"), web.count("/")), ("sent".into(), 2));
    l.text("plan new");
    l.plugins.restore(&backup, &["web".into()], &Keep::default()).unwrap();
    l.text("plugin forget web yes");
    assert_eq!(l.keyring.names("plugin:web").unwrap().len(), 0);
}
