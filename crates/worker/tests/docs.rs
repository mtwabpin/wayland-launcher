//! What docs/PLUGINS.md shows has to work.
mod common;
use common::{Launcher, folder};
use launcher_core::page::Body;
use launcher_core::{Event, PageEvent};
use launcher_plugins::Http;
use serde_json::json;

const DOCS: &str = include_str!("../../../docs/PLUGINS.md");

fn blocks(kind: &str) -> Vec<&'static str> {
    DOCS.split("```").skip(1).step_by(2).filter_map(|b| b.strip_prefix(kind)?.strip_prefix('\n')).collect()
}

#[test]
fn the_examples_work() {
    let (toml, lua, js) = (blocks("toml"), blocks("lua"), blocks("js"));
    assert_eq!((toml.len(), lua.len(), js.len()), (1, 2, 1));
    let l = Launcher::bare(folder(), Http::default());
    let own = l.dir.join("launcher/plugins/rain");
    std::fs::create_dir_all(&own).unwrap();
    for (main, code) in [("main.lua", lua[0]), ("main.js", js[0])] {
        std::fs::write(own.join("plugin.toml"), toml[0].replace("main.lua\"", &format!("{main}\""))).unwrap();
        std::fs::write(own.join(main), code).unwrap();
        l.text("plugin reload");
        l.text("plugin allow rain");
        l.text("plugin disable rain"); // Its timer has nothing to say here.
        l.text("plugin enable rain");
        assert_eq!(l.search("r Utrecht")[0].title, "Rain in Utrecht");
        assert!(l.error("rain Utrecht").contains("api.example.org"));
    }

    l.install("todo", "[[command]]\nname = 'todo'\n", &[("main.lua", lua[1])]);
    l.text("plugin allow todo");
    l.engine.submit("todo");
    let page = || l.wait(|e| if let Event::Page(p) = e { Some(p.clone()) } else { None });
    let rows = |p: &launcher_core::Page| if let Body::List { rows, .. } = &p.cards[0].body { rows.clone() } else { panic!("{p:?}") };
    let p = page();
    assert!(rows(&p).is_empty());
    l.engine.page_event(&p, PageEvent::Submit { card: "new".into(), values: [("text".to_string(), json!("Milk"))].into() });
    let row = rows(&page())[0].clone();
    assert_eq!((row.title.as_str(), row.check), ("Milk", None));
    l.engine.page_event(&p, PageEvent::Check { card: "list".into(), row: row.id, on: true });
    assert_eq!(rows(&page())[0].check, Some(true));
}

#[test]
fn every_function_is_there() {
    let missing: Vec<&str> =
        launcher_worker::FUNCTIONS.iter().copied().filter(|f| *f != "out.set" && !DOCS.contains(&format!("{f}("))).collect();
    let missing: Vec<&str> = missing.into_iter().filter(|f| *f != "page.open" || !DOCS.contains("page.open {")).collect();
    assert!(missing.is_empty(), "{missing:?}");
}
