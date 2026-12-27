//! The settings `window.hide` and `window.order` as one list: a switch for each kind of result, and buttons that move it up.
use super::{button, card, origin};
use crate::config::RESULTS;
use crate::page::{Body, Card, Row};
use crate::settings::Loaded;
use crate::{Line, Tone};
use serde_json::Value;

pub const CARD: &str = "results";
pub const HIDE: &str = "window.hide";
pub const ORDER: &str = "window.order";
const FIRST: &str = "first";
const UP: &str = "up";
const NONE: &str = "none";

/// Its name for people, and what it is, in so few letters that they fit into a narrow window.
fn about(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "apps" => ("Apps", "Those that are installed"),
        "windows" => ("Windows", "Those that are open now"),
        "commands" => ("Commands", "Typed in full they always come up"),
        "plugins" => ("Plugins", "What they find, and their commands"),
        _ => ("The web", "Always last, never chosen by itself"),
    }
}

fn row(kind: &str, loaded: &Loaded) -> Row {
    let window = &loaded.config.window;
    let (title, subtitle) = about(kind);
    let place = window.order.iter().position(|k| k == kind);
    let buttons = match place {
        _ if kind == "web" => vec![],
        None => vec![button(FIRST, "First")],
        Some(0) => vec![button(NONE, "No place")],
        Some(_) => vec![button(UP, "Up"), button(NONE, "No place")],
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

/// Those with a place in their order, and then the others.
pub fn cards(loaded: &Loaded) -> [Card; 2] {
    let order = &loaded.config.window.order;
    let others = RESULTS.into_iter().filter(|kind| !order.iter().any(|k| k == kind));
    let rows = order.iter().map(String::as_str).chain(others).map(|kind| row(kind, loaded)).collect();
    let mut about = "What fits best comes first. A kind with a place comes before all others.".to_string();
    if let Some(from) = [HIDE, ORDER].into_iter().map(|name| origin(loaded, name)).find(|from| !from.is_empty()) {
        about += &format!(" · {}", crate::sentence(from));
    }
    [
        card("about results", "What comes up while you type", Body::Text(vec![Line::toned(&about, Tone::Dim)])),
        card(CARD, "", Body::List { rows, search: false, empty: String::new() }),
    ]
}

/// A button was pressed: before all others, up by one, or no place any more.
pub fn moved(order: &mut Vec<Value>, kind: &str, button: &str) {
    let place = order.iter().position(|k| k.as_str() == Some(kind));
    match (button, place) {
        (FIRST, None) => order.insert(0, kind.into()),
        (UP, Some(i)) if i > 0 => order.swap(i, i - 1),
        (NONE, Some(i)) => drop(order.remove(i)),
        _ => {}
    }
}
