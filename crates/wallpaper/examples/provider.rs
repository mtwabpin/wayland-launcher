//! The launcher without its window, for tests/nested.sh: runs lines from standard input and prints what comes of them. Besides commands
//! there are "?text" for a search, "search text" for one that says so when there are other results, "open" and "close" for the window,
//! "colours" for those of the theme now, "desktop light" and "desktop dark" for what the desktop says it wants, "give weather.rain 0.5" as a plugin does it ("give weather.rain" takes it back) and "wait 0.5". On the
//! page there are "select 3", "enter koi", "button use" and "change 0/koi/speed 0.5". Ends with its input, or after a minute.
use launcher_core::page::{Body, Card, Page};
use launcher_core::{Commands, Database, Engine, Event, Icon, PageEvent, Provider, Query, State};
use launcher_shader::Shaders;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn print(c: &Card) {
    match &c.body {
        Body::Text(lines) => println!("{}: {} | {}", c.id, c.title, lines.iter().map(|l| l.text()).collect::<Vec<_>>().join(" | ")),
        Body::Gallery { tiles, selected } => {
            let notes: Vec<_> = tiles.iter().filter(|t| !t.note.is_empty()).map(|t| format!("{} {}", t.id, t.note)).collect();
            println!(
                "{}: {} pictures of {}, at {selected:?}, {notes:?}",
                c.id,
                tiles.iter().filter(|t| t.picture.is_some()).count(),
                tiles.len()
            );
        }
        Body::Shader { source, params } => println!("{}: {source} {params:?}", c.id),
        Body::Form { fields, .. } => println!("{}: {:?}", c.id, fields.iter().map(|f| (&f.id, &f.input)).collect::<Vec<_>>()),
        _ => println!("{}: something else", c.id),
    }
}

fn main() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(60));
        std::process::exit(124)
    });
    let (log, _) = Database::open(&launcher_core::paths::state());
    let shaders = Arc::new(Shaders::default());
    let own = Commands::default();
    let (engine, events) = Engine::new(own.config(), Arc::new(log), vec![Arc::new(own), shaders.clone()]);
    let page = Arc::new(Mutex::new(Arc::new(Page::default())));
    let shown = page.clone();
    std::thread::spawn(move || {
        while let Ok(event) = events.recv_blocking() {
            match event {
                Event::Results { items, .. } => {
                    println!(
                        "{} results, {} with a picture",
                        items.len(),
                        items.iter().filter(|i| matches!(i.icon, Icon::File(_))).count()
                    );
                }
                Event::Page(p) => {
                    println!("page {}", p.title);
                    p.cards.iter().for_each(print);
                    *shown.lock().unwrap() = p;
                }
                Event::Card { card, .. } => print(&card),
                Event::ClosePage { .. } => println!("page closed"),
                Event::Hide => println!("window hidden"),
                _ => {}
            }
        }
    });
    let on_page = |event| engine.page_event(&page.lock().unwrap().clone(), event);
    for line in std::io::stdin().lines().map_while(Result::ok) {
        if let Some(text) = line.strip_prefix('?') {
            for i in shaders.search(&Query::new(text)) {
                println!("{} | {:?} | {:?} | {:?}", i.title, i.icon, i.action, i.more);
            }
        } else if let Some(text) = line.strip_prefix("search ") {
            engine.search(text);
        } else if let Some(seconds) = line.strip_prefix("wait ") {
            std::thread::sleep(Duration::from_secs_f64(seconds.parse().expect("seconds")));
        } else if let Some(n) = line.strip_prefix("select ") {
            on_page(PageEvent::Select { card: "gallery".into(), index: n.parse().expect("a number") });
        } else if let Some(row) = line.strip_prefix("enter ") {
            on_page(PageEvent::Row { card: "gallery".into(), row: row.into(), button: None });
        } else if let Some(button) = line.strip_prefix("button ") {
            on_page(PageEvent::Button(button.into()));
        } else if let Some((field, value)) = line.strip_prefix("change ").and_then(|c| c.split_once(' ')) {
            on_page(PageEvent::Change { card: "settings".into(), field: field.into(), value: serde_json::from_str(value).expect("JSON") });
        } else if let Some(number) = line.strip_prefix("give ") {
            let (name, value) = number.split_once(' ').map_or((number, None), |(name, v)| (name, Some(v.parse().expect("a number"))));
            engine.give(name, value);
        } else if line == "open" {
            engine.opened();
        } else if line == "close" {
            engine.closed();
        } else if line == "log" {
            println!("{}", engine.log(None, 1).first().map(|e| e.text().replace('\n', " / ")).unwrap_or_default());
        } else if line == "colours" {
            let t = &engine.config().theme;
            println!("{} {} {:06x} {:06x}", t.name, if t.light { "light" } else { "dark" }, t.bg, t.accent);
        } else if let Some(wish) = line.strip_prefix("desktop ") {
            engine.surround(|around| (around.light, around.known) = (wish == "light", true));
        } else if let Some(id) = engine.submit(&line) {
            while engine.running().contains(&id) {
                std::thread::sleep(Duration::from_millis(5));
            }
            let entry = engine.log(None, 1).remove(0);
            match entry.state {
                State::Failed(e) => println!("failed: {e}"),
                _ => println!("{}", entry.text()),
            }
        }
    }
    engine.end();
}
