//! "Search the web for …": the last result, the command `web`, and a command for each search in the settings, such as `yt`. What somebody types goes
//! out only when they choose it.
use launcher_core::entry::clean;
use launcher_core::{Action, CommandInfo, Icon, Item, Kind};
use serde_json::json;
use std::collections::BTreeMap;

/// Below everything else. The lowest number of all has no positive one, and the list is sorted by that.
const LAST: i32 = -i32::MAX;
/// Of what was typed, in the title. The search gets all of it.
const SHOWN: usize = 100;

/// Whether to offer a search for this line. Enter takes the only result there is, so a line that the launcher can run must not get one: it would go to
/// a search engine instead. `known` knows the names of commands and aliases.
pub fn offers(line: &str, known: impl Fn(&str) -> bool) -> bool {
    let words: Vec<&str> = line.split_whitespace().collect();
    let chain = words.iter().any(|w| matches!(*w, "|" | "&&"));
    words.first().is_some_and(|first| !first.starts_with('$') && !chain && (words.len() == 1 || !known(first)))
}

pub fn row(line: &str) -> Item {
    let text = clean(line.trim());
    let mut shown: String = text.chars().take(SHOWN).collect();
    if shown.len() < text.len() {
        shown.push('…');
    }
    Item {
        id: "web".into(),
        title: format!("Search the web for “{shown}”"),
        subtitle: "Opens your browser".into(),
        icon: Icon::Builtin("search".into()),
        kind: Kind::Web,
        matched: vec![],
        score: LAST,
        action: Action::Activate(json!({ "web": text })),
        more: vec![],
        choice: launcher_core::Choice::ByHand,
        provider: String::new(),
    }
}

/// They need words, so Enter on the name alone only waits for them.
pub fn commands(searches: &BTreeMap<String, String>) -> impl Iterator<Item = CommandInfo> {
    searches.iter().map(|(name, address)| {
        let host = address.split('/').nth(2).unwrap_or(address);
        let about = format!("Search {} in your browser", host.strip_prefix("www.").unwrap_or(host));
        CommandInfo { name: name.clone(), usage: "<text>".into(), about }
    })
}

/// The address of the search. Every sign that could mean something to an address or a shell is encoded.
pub fn address(command: &str, template: &str, text: &str) -> Result<String, String> {
    if template.is_empty() {
        return Err("searching the web is switched off: web_search is empty in the settings".into());
    }
    let words = crate::url::encoded(text.trim().as_bytes(), false);
    if words.is_empty() {
        return Err(format!("say what to search for: {command} rust traits"));
    }
    if words.len() > 8000 {
        return Err("this is too long to search for".into());
    }
    Ok(template.replacen("%s", &words, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_for_lines_that_do_not_run() {
        let offered = |line: &str| offers(line, |word| ["open", "copy", "gs"].contains(&word));
        for line in
            ["rust traits", "open", "opening times", "what's new", "say \"hi", "2+2", "AT&T", "a|b", " cats ", "Open day", "5 $ in €"]
        {
            assert!(offered(line), "{line}");
        }
        for line in ["", "  ", "$", "$ ls", "  $ls", "open firefox", "gs -s", "open \"never closed", "2+2 | copy", "2+2 && 3+3"] {
            assert!(!offered(line), "{line}");
        }
    }

    #[test]
    fn addresses() {
        let of = |text: &str| address("web", "https://duckduckgo.com/?q=%s", text);
        assert_eq!(of(" rust  traits ").unwrap(), "https://duckduckgo.com/?q=rust%20%20traits");
        assert_eq!(of("a&b=c#d+e%s$(x)`'\"\\é").unwrap(), "https://duckduckgo.com/?q=a%26b%3Dc%23d%2Be%25s%24%28x%29%60%27%22%5C%C3%A9");
        assert_eq!(address("yt", "https://a.example/%s/all", "a/../b").unwrap(), "https://a.example/a%2F..%2Fb/all");
        assert!(address("web", "", "a").unwrap_err().contains("switched off"));
        assert!(address("yt", "https://a.example/%s", "  ").unwrap_err().contains("what to search for: yt"));
        assert!(of(&"é".repeat(5000)).unwrap_err().contains("too long"));
    }

    #[test]
    fn the_row() {
        let item = row(&format!(" a\u{7}b\u{202e} {}", "é".repeat(200)));
        assert!(item.title.starts_with("Search the web for “ab é") && item.title.ends_with("é…”") && item.title.chars().count() < 130);
        assert_eq!(item.action, Action::Activate(json!({ "web": format!("ab {}", "é".repeat(200)) })));
        assert!(-item.score > 0);
    }
}
