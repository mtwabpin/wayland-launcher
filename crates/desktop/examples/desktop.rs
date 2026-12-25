//! Tries the desktop providers without a window. Reads one step a line and answers with lines that end with a single ".":
//!   ? text   search and list the results
//!   ! text   search and press Enter on the first result
//!   > line   run a line and show its log entry
//!
//! Only inside tools/nested and with buses of your own: it controls whatever it finds. crates/desktop/check.sh uses it.
use launcher_core::config::Config;
use launcher_core::{Activation, Block, Engine, Event, Item, Line, Source, State, store::Memory};
use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

fn main() {
    let own = |v| std::env::var(v).is_ok_and(|a| !a.contains("/run/user/") && !a.contains("/run/dbus"));
    assert!(own("DBUS_SESSION_BUS_ADDRESS") && own("DBUS_SYSTEM_BUS_ADDRESS"), "set both bus addresses to buses of your own first");
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    assert!(!runtime.is_empty() && !runtime.starts_with("/run/user"), "this is the user's own session");

    let config = Config { clipboard: true, ..Default::default() };
    let (engine, events) = Engine::new(config, Arc::new(Memory::default()), launcher_desktop::providers(Box::new(|_| None)));
    for step in std::io::stdin().lines() {
        let step = step.unwrap();
        let (what, text) = step.split_once(' ').unwrap_or((&step, ""));
        match what {
            "?" | "!" => {
                let number = engine.search(text);
                let items = loop {
                    if let Event::Results { search, items, whole: true } = events.recv_blocking().unwrap()
                        && search == number
                    {
                        break items;
                    }
                };
                items.iter().for_each(show);
                match items.first() {
                    Some(first) if what == "!" => {
                        engine.activate(first, 0, Activation::default());
                        while !matches!(events.recv_blocking().unwrap(), Event::Hide | Event::Entry(_)) {}
                    }
                    _ => {}
                }
            }
            _ => {
                let id = engine.submit_from(text, Source::User).unwrap();
                while engine.running().contains(&id) {
                    std::thread::sleep(Duration::from_millis(2));
                }
                let entry = engine.log(None, 1).remove(0);
                for block in &entry.blocks {
                    match block {
                        Block::Text(lines) | Block::Output(lines) => lines.iter().map(Line::text).for_each(|l| println!("{l}")),
                        Block::List(items) => items.iter().for_each(show),
                        Block::Table { rows, .. } => rows.iter().for_each(|r| println!("{}", r.join(" | "))),
                        other => println!("{other:?}"),
                    }
                }
                if let State::Failed(why) = &entry.state {
                    println!("failed: {why}");
                }
            }
        }
        println!(".");
        std::io::stdout().flush().unwrap();
    }
}

fn show(item: &Item) {
    println!("{} | {} | {}", item.title, item.subtitle, item.score);
}
