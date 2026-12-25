//! What to say about a line that nobody knows, but that a plugin of ours would. This list and nothing else, because plugins can be off, and
//! then nothing of one is read. A test compares it with the plugins.
use crate::host::{Host, Plugin};
use crate::plugins::{OFF, sentence};
use std::sync::Arc;

/// Id and name, and its commands.
const OURS: [(&str, &str, &[&str]); 5] = [
    ("currency", "Currency", &["currency"]),
    ("feeds", "Feeds", &["feeds"]),
    ("notes", "Notes", &["note", "notes"]),
    ("todo", "Todo", &["todo"]),
    ("weather", "Weather", &["weather"]),
];
const MONEY: &str = "usd eur gbp jpy chf cad aud nzd cny hkd sgd krw inr idr myr php thb vnd twd sek nok dkk isk pln czk huf ron bgn uah rub try ils \
    zar egp aed sar brl mxn ars clp cop btc dollar dollars euro euros pound pounds sterling yen yuan renminbi franc francs rupee rupees won real \
    reais zloty shekel shekels hryvnia forint baht rand bitcoin bitcoins";
const SIGNS: &str = "$€£¥₹₩₺₴₽₪₫฿₱₿";

/// While plugins are off.
pub fn off(line: &str) -> Option<String> {
    ours(line).map(|(_, name)| format!("{name} does this, a plugin that comes with the launcher. {OFF}"))
}

/// While they are on: how to get the plugin for this line, or why it can't run.
pub fn on(host: &Host, line: &str) -> Option<String> {
    let first = line.split_whitespace().next()?;
    let named = |p: &Arc<Plugin>| p.id == first || p.manifest.as_ref().is_some_and(|m| m.commands.iter().any(|c| c.name == first));
    let ours = ours(line);
    let Some(plugin) = host.plugins().into_iter().find(named).or_else(|| host.plugin(ours?.0)) else {
        let (id, name) = ours?;
        host.offer(id)?;
        return Some(format!("{name} does this, a plugin that comes with the launcher. Type “plugin add {id}” first"));
    };
    match plugin.ready() {
        Err(why) => Some(sentence(why)),
        // The user was faster than its search.
        Ok(_) => ours.filter(|(id, _)| *id == plugin.id && *id != first).map(|(id, _)| format!("Type “{id} {line}”, or choose the result")),
    }
}

/// Id and name of the plugin that this line is for.
fn ours(line: &str) -> Option<(&'static str, &'static str)> {
    let first = line.split_whitespace().next()?;
    let named = OURS.iter().find(|(id, _, commands)| *id == first || commands.contains(&first));
    named.or_else(|| OURS.first().filter(|_| is_money(line))).map(|(id, name, _)| (*id, *name))
}

/// "20 usd to eur", "$20 in euros", "usd eur": nothing but money, with an amount or a second currency.
fn is_money(line: &str) -> bool {
    let (mut amounts, mut kinds, mut text) = (0, 0, String::new());
    let mut before = ' ';
    for c in line.to_lowercase().chars() {
        // "20usd" and "$20" are two words.
        if SIGNS.contains(c) || c == '=' || c.is_ascii_digit() && before.is_alphabetic() || c.is_alphabetic() && before.is_ascii_digit() {
            text.push(' ');
        }
        text.push(c);
        if SIGNS.contains(c) || c == '=' {
            text.push(' ');
        }
        before = c;
    }
    for word in text.split_whitespace() {
        if word.starts_with(|c: char| c.is_ascii_digit()) && word.chars().all(|c| c.is_ascii_digit() || ".,".contains(c)) {
            amounts += 1;
        } else if MONEY.split_whitespace().any(|m| m == word) || word.chars().all(|c| SIGNS.contains(c)) {
            kinds += 1;
        } else if !["to", "in", "into", "="].contains(&word) {
            return false;
        }
    }
    amounts <= 1 && (1..=2).contains(&kinds) && amounts + kinds > 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_right() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
        let mut all: Vec<_> = std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        all.sort();
        assert_eq!(all, OURS.map(|o| o.0));
        for (id, name, commands) in OURS {
            let m = crate::manifest::parse(&std::fs::read_to_string(folder.join(id).join("plugin.toml")).unwrap()).unwrap();
            assert_eq!((m.id.as_str(), m.name.as_str()), (id, name));
            assert_eq!(m.commands.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), commands);
        }
        // Every name of money that the plugin knows.
        let code = std::fs::read_to_string(folder.join("currency/main.lua")).unwrap();
        let names = code.split_once("local NAMES = {").unwrap().1.split_once('}').unwrap().0;
        for name in names.split(',').filter_map(|n| Some(n.split_once('=')?.0.trim())) {
            assert!(is_money(&format!("20 {name}")), "{name}");
        }
    }

    #[test]
    fn lines() {
        for (line, id) in [
            ("weather tokyo", "weather"),
            ("note", "notes"),
            ("notes", "notes"),
            ("20 usd to eur", "currency"),
            ("20usd=eur", "currency"),
            ("$20 in euros", "currency"),
            ("2,5 € to £", "currency"),
            ("usd eur", "currency"),
            ("1.234,50 EUR", "currency"),
        ] {
            assert_eq!(ours(line).map(|o| o.0), Some(id), "{line}");
        }
        for line in [
            "", "weathers", "my weather", "20 km to mi", "euro", "to", "20", "20 30 usd", "usd eur gbp", "try firefox", "$ echo 20",
            "pound cake", "20 usd to paris",
        ] {
            assert_eq!(ours(line), None, "{line}");
        }
        assert!(
            off("20 usd to eur").unwrap().starts_with("Currency does this") && off("weather tokyo").unwrap().contains("plugins = false")
        );
    }
}
