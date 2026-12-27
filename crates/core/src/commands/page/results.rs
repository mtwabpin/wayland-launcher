//! The settings `window.hide` and `window.order` as one list: a switch for each kind of result, and buttons that move it up.
use super::{button, card, origin};
use crate::config::RESULTS;
use crate::page::{Body, Card, Row};
use crate::settings::Loaded;
use serde_json::Value;

pub const CARD: &str = "results";
pub const HIDE: &str = "window.hide";
pub const ORDER: &str = "window.order";
const UP: &str = "up";
const NORMAL: &str = "normal";

/// Its name for people, and what it is.
fn about(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "apps" => ("Apps", "Those that are installed"),
        "windows" => ("Windows", "Those that are open now"),
        "commands" => ("Commands", "And aliases. One that you type in full always comes up"),
        "plugins" => ("Plugins", "What they find, and their commands"),
        _ => ("The web", "Always the last one, and never chosen by itself"),
    }
}

fn row(kind: &str, loaded: &Loaded) -> Row {
    let window = &loaded.config.window;
    let (title, subtitle) = about(kind);
    let place = window.order.iter().position(|k| k == kind);
    let buttons = match place {
        _ if kind == "web" => vec![],
        None => vec![button(UP, "Up")],
        Some(0) => vec![button(NORMAL, "Like the others")],
        Some(_) => vec![button(UP, "Up"), button(NORMAL, "Like the others")],
    };
    Row {
        id: kind.into(),
        title: title.into(),
        subtitle: subtitle.into(),
        note: place.map(|i| ["Comes first", "Second", "Third", "Fourth"][i.min(3)].into()).unwrap_or_default(),
        on: Some(!window.hide.iter().any(|k| k == kind)),
        buttons,
        ..Row::default()
    }
}

/// In the order in which they come. What fits best comes first among those without a place.
pub fn list(loaded: &Loaded) -> Card {
    let order = &loaded.config.window.order;
    let others = RESULTS.into_iter().filter(|kind| !order.iter().any(|k| k == kind));
    let rows = order.iter().map(String::as_str).chain(others).map(|kind| row(kind, loaded)).collect();
    let title = "What comes up while you type";
    let title = match [HIDE, ORDER].into_iter().map(|name| origin(loaded, name)).find(|from| !from.is_empty()) {
        Some(from) => format!("{title} · {from}"),
        None => title.to_string(),
    };
    card(CARD, &title, Body::List { rows, search: false, empty: String::new() })
}

/// A button was pressed: up by one, or no place of its own any more.
pub fn moved(order: &mut Vec<Value>, kind: &str, button: &str) {
    let place = order.iter().position(|k| k.as_str() == Some(kind));
    match (button, place) {
        (UP, None) => order.push(kind.into()),
        (UP, Some(i)) if i > 0 => order.swap(i, i - 1),
        (NORMAL, Some(i)) => drop(order.remove(i)),
        _ => {}
    }
}
