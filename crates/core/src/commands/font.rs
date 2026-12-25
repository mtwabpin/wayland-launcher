//! `font`: which fonts there are, and which ones the launcher uses.
use super::change::{quoted, shown};
use super::{Own, item};
use crate::provider::Output;
use crate::{Action, Block, Engine, Event, Kind, entry, parse};
use std::collections::BTreeMap;
use std::sync::mpsc::sync_channel;
use std::time::Duration;

/// The window knows the fonts. It may be busy, or there may be none.
const PATIENCE: Duration = Duration::from_secs(1);
/// Of the names in one list.
const MOST: usize = 500;

/// The names of all fonts, in the order of the alphabet. None: nobody answered.
fn fonts(engine: &Engine) -> Option<Vec<String>> {
    let (answer, all) = sync_channel(1);
    engine.send(Event::Fonts(answer));
    let all = all.recv_timeout(PATIENCE).ok()?;
    let fits = |n: &String| !n.trim().is_empty() && n.len() <= 100 && !n.starts_with('.') && entry::clean(n) == **n;
    // The same name comes once for each of its files.
    let all: BTreeMap<String, String> = all.into_iter().filter(fits).take(20_000).map(|n| (n.to_lowercase(), n)).collect();
    Some(all.into_values().collect())
}

impl Own {
    pub fn font(&self, engine: &Engine, what: &str, out: &Output) -> Result<(), String> {
        let (first, rest) = parse::first_word(what);
        match (first, rest) {
            ("size", _) => return self.one(engine, &format!("font.size {rest}"), out),
            ("reset", "") => return self.take_back(engine, ["font.mono", "font.sans", "font.size"].map(String::from).into(), out),
            _ => {}
        }
        // “mono” and “sans” can be the beginning of a name as well: “Sans Forgetica”.
        let all = fonts(engine);
        let named = |name: &str| all.iter().flatten().find(|n| n.to_lowercase() == name.to_lowercase()).cloned();
        let (key, wanted) = match first {
            _ if named(what).is_some() => ("font.mono", what),
            "mono" => ("font.mono", rest),
            "sans" => ("font.sans", rest),
            _ => ("font.mono", what),
        };
        let wanted = match parse::words(wanted).as_deref() {
            Ok([one]) => one.clone(),
            _ => wanted.to_string(),
        };
        if wanted.is_empty() {
            return self.fonts(engine, all.ok_or("the window didn't say which fonts there are")?, "", key, out);
        }
        match (named(&wanted), all) {
            (Some(name), _) => self.one(engine, &format!("{key} {}", quoted(&name)), out),
            (None, None) => {
                self.one(engine, &format!("{key} {}", quoted(&wanted)), out)?;
                out.dim("Whether there is such a font, nobody could say. If not, another one is used.");
                Ok(())
            }
            (None, Some(all)) => {
                let part = wanted.to_lowercase();
                let some: Vec<String> = all.iter().filter(|n| n.to_lowercase().contains(&part)).cloned().collect();
                if !some.is_empty() {
                    return self.fonts(engine, some, &wanted, key, out);
                }
                let small: Vec<String> = all.iter().map(|n| n.to_lowercase()).collect();
                let near = parse::closest(&part, small.iter().map(String::as_str)).and_then(|n| all.iter().find(|a| a.to_lowercase() == n));
                Err(match near {
                    Some(near) => format!("there is no font “{wanted}”. Did you mean “{near}”?"),
                    None => format!("there is no font “{wanted}”. “font” shows all of them"),
                })
            }
        }
    }

    fn fonts(&self, engine: &Engine, all: Vec<String>, part: &str, key: &str, out: &Output) -> Result<(), String> {
        let config = engine.config();
        if part.is_empty() {
            out.text(&format!("For the prompt and the log: {}", shown(&config, "font.mono")));
            out.text(&format!("For names and texts: {}", shown(&config, "font.sans")));
            out.text(&format!("Size: {}", shown(&config, "font.size")));
        } else {
            out.dim(&format!("With “{part}” in the name:"));
        }
        let more = all.len().saturating_sub(MOST);
        let line = |key: &str, name: &str| format!("font {} {}", key.trim_start_matches("font."), quoted(name));
        let row = |name: String| {
            let use_of = match (name == config.font.mono, name == config.font.sans) {
                (true, true) => "In use",
                (true, false) => "In use for the prompt and the log",
                (false, true) => "In use for names and texts",
                _ => "",
            };
            let other = if key == "font.mono" {
                ("Use it for names and texts", "font.sans")
            } else {
                ("Use it for the prompt and the log", "font.mono")
            };
            let mut row = item(format!("font:{name}"), name.clone(), use_of, Kind::Command, 0, Action::Run(line(key, &name)));
            row.more = vec![(other.0.into(), Action::Run(line(other.1, &name)))];
            row
        };
        out.block(Block::List(all.into_iter().take(MOST).map(row).collect()));
        if more > 0 {
            out.dim(&format!("And {more} more. “font code” shows those with “code” in the name."));
        }
        Ok(())
    }
}
