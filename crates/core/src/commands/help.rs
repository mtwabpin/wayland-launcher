//! `help`: all commands in groups, one of them, or those that do what somebody writes: `help louder`.
use super::{enter, item, letters};
use crate::provider::{CommandInfo, Output};
use crate::{Block, Choice, Engine, Item, Kind, Line, Tone, parse};
use std::collections::BTreeSet;

/// Which commands belong together, by the provider that runs them, in this order. One that isn't here gets its own name as a title.
const GROUPS: [(&str, &[&str]); 7] = [
    ("Apps, windows and the web", &["apps", "windows", "system"]),
    ("Files and what you copied", &["files", "clipboard"]),
    ("Sums, dates and time", &["tools", "agenda"]),
    ("The computer", &["desktop", "notices", "screen_time"]),
    ("Wallpaper", &["shaders"]),
    ("The launcher", &["core", "backup", "codes"]),
    ("Plugins", &[crate::PLUGINS]),
];

/// Words that people use for what a command does, and that its description doesn't have.
#[rustfmt::skip]
const WORDS: &[(&str, &str)] = &[
    ("$", "shell terminal bash program script execute"),
    ("agenda", "events appointments schedule meeting birthday calendar today tomorrow"),
    ("alias", "shortcut abbreviation abbreviate"),
    ("apps", "programs applications software"),
    ("ask", "ai chat question llm"),
    ("backup", "save export restore import"),
    ("battery", "power charge charging"),
    ("bluetooth", "headphones headset pair wireless"),
    ("brightness", "darker brighter dim display light"),
    ("cal", "calendar week day"),
    ("calc", "math calculator plus percent arithmetic"),
    ("clear", "delete erase clean"),
    ("clipboard", "paste copied history"),
    ("close", "quit exit kill end"),
    ("codes", "2fa totp otp authenticator login"),
    ("config", "settings preferences options configure setup change"),
    ("convert", "units currency inches miles pounds celsius fahrenheit"),
    ("data", "traffic network internet usage download upload vnstat"),
    ("date", "day weekday calendar countdown"),
    ("echo", "print say write"),
    ("fetch", "neofetch system kernel memory processor uptime about"),
    ("find", "search document picture locate"),
    ("focus", "switch activate raise"),
    ("font", "letters typeface size bigger smaller larger text"),
    ("help", "manual commands usage how"),
    ("history", "earlier"),
    ("info", "version package size details running memory"),
    ("input", "recording"),
    ("installs", "installed removed updated new versions packages changes"),
    ("lock", "away password"),
    ("logout", "leave exit end session sign"),
    ("maps", "directions route place address street navigate city"),
    ("mic", "voice record talk unmute"),
    ("mute", "silent silence quiet unmute volume"),
    ("note", "memo write remember"),
    ("output", "audio"),
    ("pause", "stop music media"),
    ("pin", "favourite favorite bookmark"),
    ("play", "music media resume"),
    ("playing", "music song media player"),
    ("plugin", "extension addon script install"),
    ("poweroff", "shutdown halt turn"),
    ("previous", "back track"),
    ("profile", "performance energy saver"),
    ("remind", "reminder alarm alert notify remember"),
    ("settings", "preferences options configure setup change"),
    ("shader", "effect glsl animation"),
    ("skip", "next track"),
    ("speak", "voice tts say"),
    ("status", "problem trouble error failure lines bar"),
    ("stopwatch", "measure lap"),
    ("storage", "disk space free full folders size large du df"),
    ("suspend", "standby hibernate"),
    ("theme", "colors dark light appearance look style"),
    ("time", "clock hour timezone world"),
    ("timer", "countdown alarm egg minutes"),
    ("todo", "task tasks list"),
    ("undo", "revert mistake restore"),
    ("volume", "sound audio"),
    ("vpn", "tunnel private network wireguard"),
    ("wallpaper", "background desktop image animation"),
    ("weather", "rain temperature forecast sun"),
    ("web", "internet google duckduckgo online"),
    ("wifi", "wireless internet network wlan"),
    ("wiki", "encyclopedia article"),
    ("windows", "switch tasks"),
    ("workspace", "desktop virtual"),
    ("yt", "video"),
];

/// Words that say nothing about which command: “how do I turn off the sound”.
#[rustfmt::skip]
const SMALL: &[&str] = &[
    "a", "an", "the", "to", "my", "me", "i", "do", "does", "how", "what", "is", "it", "of", "for", "in", "on", "off", "and", "or", "with", "turn",
    "set", "show", "get", "make", "see", "use", "can", "all", "command", "something", "computer",
];

fn split(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
}

fn words(name: &str) -> &'static str {
    WORDS.iter().find(|w| w.0 == name).map_or("", |w| w.1)
}

/// Whether the description of a command, or what people call it, has a word that starts like this. For the results while somebody types.
pub fn says(c: &CommandInfo, typed: &str) -> bool {
    split(&c.about.to_lowercase()).chain(split(words(&c.name))).any(|w| w.starts_with(typed))
}

/// How well this command fits one word. 0: not at all. “sounds” means “sound” as well, but a typing mistake is looked for in what was `typed`.
fn score(c: &CommandInfo, typed: &str) -> u32 {
    let word = if typed.len() > 4 && !typed.ends_with("ss") { typed.strip_suffix('s').unwrap_or(typed) } else { typed };
    let (name, about) = (c.name.to_lowercase(), c.about.to_lowercase());
    let long = word.chars().count() > 2;
    let starts = |text: &str| long && split(text).any(|w| w.starts_with(word));
    if name == word {
        10
    } else if split(words(&c.name)).any(|w| w == word) {
        8
    } else if starts(&name) {
        7
    } else if starts(&about) || split(&about).any(|w| w == word) {
        5
    } else if starts(words(&c.name)) || starts(&c.usage.to_lowercase()) {
        4
    } else {
        // A typing mistake: it counts only when nothing fits better.
        let known = split(&name).chain(split(words(&c.name))).chain(split(&about).filter(|w| w.len() > 3));
        (typed.chars().count() > 3 && parse::closest(typed, known).is_some()) as u32
    }
}

/// The commands that do what this says, the best first: those that the most of its words are about.
pub fn find<'a>(all: &'a [CommandInfo], text: &str) -> Vec<&'a CommandInfo> {
    const MOST: usize = 8;
    let text: String = text.chars().take(1000).collect::<String>().to_lowercase();
    let mut asked: BTreeSet<&str> = split(&text).filter(|w| !SMALL.contains(w)).collect();
    if asked.is_empty() {
        asked = split(&text).collect();
    }
    let mut found: Vec<(usize, u32, &CommandInfo)> = vec![];
    for c in all {
        let scores: Vec<u32> = asked.iter().map(|w| score(c, w)).filter(|s| *s > 0).collect();
        found.push((scores.len(), scores.iter().sum(), c));
    }
    // What only looks like a typing mistake is no help beside something that is meant.
    if found.iter().any(|f| f.1 as usize > f.0) {
        found.retain(|f| f.1 as usize > f.0);
    }
    let most = found.iter().map(|f| f.0).max().unwrap_or(0);
    found.retain(|f| f.0 == most && most > 0);
    found.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.name.cmp(&b.2.name)));
    found.into_iter().take(MOST).map(|f| f.2).collect()
}

fn row(c: &CommandInfo) -> Item {
    let title = format!("{} {}", c.name, c.usage).trim_end().to_string();
    item(format!("command:{}", c.name), title, &c.about, Kind::Command, 0, enter(c))
}

/// For “help lou” while it is typed: the commands that it would show. By hand, because Enter runs the line that is there.
pub fn while_typed(all: &[CommandInfo], text: &str, score: i32) -> Vec<Item> {
    let mut found: Vec<&CommandInfo> = all.iter().filter(|c| c.name.starts_with(text)).collect();
    for c in find(all, text) {
        if !found.iter().any(|f| f.name == c.name) {
            found.push(c);
        }
    }
    let one = |(i, c): (usize, &CommandInfo)| {
        let matched = if c.name.starts_with(text) { letters(text) } else { vec![] };
        Item { matched, choice: Choice::ByHand, score: score - i as i32, ..row(c) }
    };
    found.into_iter().take(6).enumerate().map(one).collect()
}

pub fn help(engine: &Engine, about: &str, out: &Output) -> Result<(), String> {
    let mut all = engine.commands();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    if about.is_empty() {
        everything(engine, &all, out);
        return Ok(());
    }
    if one(engine, &all, about, out) {
        return Ok(());
    }
    let found = find(&all, about);
    if found.is_empty() {
        return Err(format!("There is no command “{about}”, and none that says it does this. “help” shows them all"));
    }
    out.dim("These do something like it:");
    out.block(Block::List(found.into_iter().map(row).collect()));
    Ok(())
}

fn everything(engine: &Engine, all: &[CommandInfo], out: &Output) {
    out.text(
        "Type the name of an app, a sum such as 12 * 7.5, or one of these. “help theme” says more about one, and “help louder” finds one by what it \
         does.",
    );
    let of = |c: &CommandInfo| engine.runs(&c.name).unwrap_or_default().to_string();
    let mut groups: Vec<(String, Vec<String>)> =
        GROUPS.iter().map(|(title, ids)| (title.to_string(), ids.iter().map(|id| id.to_string()).collect())).collect();
    for id in all.iter().map(of) {
        if !groups.iter().any(|g| g.1.contains(&id)) {
            groups.push((crate::sentence(&id), vec![id]));
        }
    }
    for (title, ids) in groups {
        let rows: Vec<Item> = all.iter().filter(|c| ids.contains(&of(c))).map(row).collect();
        if !rows.is_empty() {
            out.block(Block::Text(vec![Line::toned(&title, Tone::Accent)]));
            out.block(Block::List(rows));
        }
    }
    let off = &engine.config().commands_off;
    if !off.is_empty() {
        out.dim(&format!("Switched off: {}. “settings commands” switches them on again.", off.join(", ")));
    }
    out.dim("Two commands in one line: “&&” runs the second after the first, “|” gives it the text of the first.");
}

/// Everything about one command or alias. False if there is none with this name.
fn one(engine: &Engine, all: &[CommandInfo], about: &str, out: &Output) -> bool {
    let config = engine.config();
    let mut known = false;
    if let Some(c) = all.iter().find(|c| c.name == about) {
        out.text(format!("{} {}", c.name, c.usage).trim_end());
        out.dim(&c.about);
        more(&c.name).iter().for_each(|line| out.dim(line));
        known = true;
    } else if config.commands_off.iter().any(|c| c == about) {
        out.text(&off(about));
        known = true;
    }
    if let Some(line) = config.aliases.get(about) {
        out.text(&format!("“{about}” is short for: {line}"));
        known = true;
    }
    let short: Vec<&str> = config.aliases.iter().filter(|(_, line)| parse::first_word(line).0 == about).map(|(a, _)| a.as_str()).collect();
    if known && !short.is_empty() {
        out.dim(&format!("Aliases that use it: {}", short.join(", ")));
    }
    known
}

#[rustfmt::skip]
fn more(command: &str) -> &'static [&'static str] {
    match command {
        "history" => &[
            "A line that starts with a space runs, but isn't kept: not here, and not in the log once the launcher has restarted.",
            "The same goes for a line with something in it that is no command. It may be a password that was meant for another window.",
        ],
        "clear" => &["The lines you typed are still in the history: “history clear” forgets them."],
        "clipboard" => &["Passwords stay out only when the program they come from marks them as secret. Some password managers don't."],
        "config" => &[
            "config glass 0.2 · config clipboard on · config files.folders ~/Documents \"~/My files\" · config files.folders + /data",
            "What you change here counts until config.toml says something else than it does now. “config reset glass” takes it back.",
        ],
        "font" => &["font Fira Code · font sans Inter · font size 1.2 · font reset"],
        "status" => &["config window.lines log · config window.lines bottom: shows the lines all the time, above the log or one in the last line."],
        "undo" => &["For settings and aliases, one change each time, back to when the launcher started."],
        _ => &[],
    }
}

/// About a command that is switched off.
pub fn off(name: &str) -> String {
    format!("The command “{name}” is switched off. This switches it on again: config commands_off - {name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<CommandInfo> {
        [
            ("volume", "[<0 to 100, +5 or -5>]", "How loud it is, or make it louder and quieter"),
            ("mute", "", "Sound off, or on again"),
            ("mic", "[mute]", "How loud the microphone is, change it, or mute it"),
            ("brightness", "[<1 to 100>]", "How bright the screen is, or change it"),
            ("lock", "", "Lock the screen"),
            ("theme", "[<name>]", "Change the colours"),
            ("wifi", "[on | off | <network>]", "Known networks in reach, connect to one, or Wi-Fi on and off"),
            ("timer", "<length>", "Count down in the log"),
            ("poweroff", "", "Shut the computer down"),
            ("yt", "<text>", "Search youtube.com in your browser"),
            ("feed", "", "News · Feeds"),
        ]
        .map(|(a, b, c)| CommandInfo { name: a.into(), usage: b.into(), about: c.into() })
        .into()
    }

    #[test]
    fn by_what_they_do() {
        let all = all();
        let first = |text: &str| find(&all, text).first().map_or("", |c| &c.name).to_string();
        for (text, expected) in [
            ("louder", "volume"),
            ("make it louder", "volume"),
            ("silent", "mute"),
            ("how do I dim the screen?", "brightness"),
            ("Dark Colors", "theme"),
            ("shutdown", "poweroff"),
            ("watch a video", "yt"),
            ("countdown", "timer"),
            ("networks", "wifi"),
            ("wi-fi", "wifi"),
            ("volume", "volume"),
            ("news", "feed"),
            // Typing mistakes.
            ("brigthness", "brightness"),
            ("wireles", "wifi"),
            ("colurs", "theme"),
            // Nothing.
            ("zebra", ""),
            ("", ""),
            ("???", ""),
        ] {
            assert_eq!(first(text), expected, "{text}: {:?}", find(&all, text).iter().map(|c| &c.name).collect::<Vec<_>>());
        }
        let names = |text: &str| find(&all, text).iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("screen"), ["brightness", "lock"]);
        assert!(names("turn off the sound").contains(&"mute".to_string()));
        assert!(find(&all, &"loud ".repeat(10_000)).len() <= 8);
        let typed =
            |text: &str| while_typed(&all, text, 9).iter().map(|i| i.title.split(' ').next().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!((typed("vol"), typed("loud")), (vec!["volume".to_string(), "mute".into()], vec!["mic".into(), "volume".into()]));
    }

    #[test]
    fn words_are_single_and_small() {
        for (name, words) in WORDS {
            assert!(split(words).all(|w| w == w.to_lowercase() && w != *name), "{name}");
        }
        assert!(WORDS.is_sorted_by(|a, b| a.0 < b.0));
    }
}
