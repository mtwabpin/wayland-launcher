//! The launcher's own commands, and all command names as search results.
use crate::provider::{Call, CommandInfo, Output, Provider, Query};
use crate::{Action, Block, Engine, Icon, Item, Kind, parse};
use std::sync::{Arc, OnceLock, Weak};

/// Scores in the groups the apps use. An app that starts with the text comes before a command that does.
const EXACT: i32 = 1500;
const START: i32 = 790;
const ABOUT: i32 = 590;

#[derive(Default)]
pub struct Commands {
    engine: OnceLock<Weak<Engine>>,
}

impl Commands {
    pub fn new() -> Commands {
        Commands::default()
    }
    fn engine(&self) -> Result<Arc<Engine>, String> {
        self.engine.get().and_then(Weak::upgrade).ok_or_else(|| "The launcher is about to end".into())
    }
}

impl Provider for Commands {
    fn id(&self) -> &str {
        "core"
    }
    fn start(&self, engine: Weak<Engine>) {
        let _ = self.engine.set(engine);
    }

    fn commands(&self) -> Vec<CommandInfo> {
        [
            ("help", "[command]", "Everything you can type"),
            ("history", "[text]", "Lines you typed before. “history clear” forgets them"),
            ("clear", "", "Empty the log"),
        ]
        .map(|(name, usage, about)| CommandInfo { name: name.into(), usage: usage.into(), about: about.into() })
        .into()
    }

    fn search(&self, query: &Query) -> Vec<Item> {
        let Ok(engine) = self.engine() else { return vec![] };
        search(&query.text, &engine)
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let engine = self.engine()?;
        match call.name.as_str() {
            "help" => help(&engine, call.rest.trim(), out),
            "history" => history(&engine, call.rest.trim(), out),
            "clear" => {
                out.forget();
                engine.clear();
                Ok(())
            }
            other => Err(format!("“{other}” isn't ready yet")),
        }
    }
}

fn item(id: String, title: String, subtitle: &str, kind: Kind, score: i32, action: Action) -> Item {
    let icon = Icon::Builtin(if kind == Kind::History { "history" } else { "command" }.into());
    Item { id, title, subtitle: subtitle.into(), icon, kind, matched: vec![], score, action, more: vec![], provider: String::new() }
}

/// What Enter does on the name of a command: run it, or wait for what it needs.
fn enter(c: &CommandInfo) -> Action {
    if c.usage.starts_with('<') { Action::Fill(format!("{} ", c.name)) } else { Action::Run(c.name.clone()) }
}

fn search(text: &str, engine: &Engine) -> Vec<Item> {
    let text = text.trim_start();
    // A shell line, which another provider shows.
    if text.is_empty() || text.starts_with('$') {
        return vec![];
    }
    let (word, rest) = parse::first_word(text);
    let config = engine.config();
    // An alias hides a command with the same name, as it does when the line runs.
    let mut all: Vec<(CommandInfo, bool)> = config
        .aliases
        .iter()
        .map(|(name, line)| (CommandInfo { name: name.clone(), usage: String::new(), about: line.clone() }, true))
        .collect();
    all.extend(engine.commands().into_iter().filter(|c| !config.aliases.contains_key(&c.name)).map(|c| (c, false)));

    let typed = word.to_lowercase();
    let args = text.len() > word.len();
    let mut out = vec![];
    for (c, alias) in &all {
        let id = format!("{}:{}", if *alias { "alias" } else { "command" }, c.name);
        if args {
            // The command is known, so this line is the best answer there is.
            if c.name == word {
                let about = if c.usage.is_empty() { c.about.clone() } else { format!("{} {}  {}", c.name, c.usage, c.about) };
                let action = if rest.is_empty() { enter(c) } else { Action::Run(text.trim_end().into()) };
                out.push(Item { matched: letters(word), ..item(id, text.trim_end().into(), &about, Kind::Command, EXACT, action) });
            }
            continue;
        }
        let score = if c.name == word {
            EXACT
        } else if c.name.to_lowercase().starts_with(&typed) {
            START
        } else if !alias && typed.chars().count() > 2 && c.about.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(&typed)) {
            ABOUT
        } else {
            continue;
        };
        let matched = if score == ABOUT { vec![] } else { letters(word) };
        out.push(Item { matched, ..item(id, c.name.clone(), &c.about, Kind::Command, score, enter(c)) });
    }
    out.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.cmp(&b.title)));
    out
}

fn letters(word: &str) -> Vec<u32> {
    (0..word.chars().count() as u32).collect()
}

fn help(engine: &Engine, about: &str, out: &Output) -> Result<(), String> {
    let mut all = engine.commands();
    let config = engine.config();
    if about.is_empty() {
        out.text("Type the name of an app, a sum such as 12 * 7.5, or one of these. “help theme” says more about one.");
        all.sort_by(|a, b| a.name.cmp(&b.name));
        let items = all.iter().map(|c| {
            let title = format!("{} {}", c.name, c.usage).trim_end().to_string();
            item(format!("command:{}", c.name), title, &c.about, Kind::Command, 0, enter(c))
        });
        out.block(Block::List(items.collect()));
        out.dim("Two commands in one line: “&&” runs the second after the first, “|” gives it the text of the first.");
        return Ok(());
    }
    let mut known = false;
    if let Some(c) = all.iter().find(|c| c.name == about) {
        out.text(format!("{} {}", c.name, c.usage).trim_end());
        out.dim(&c.about);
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
    if known { Ok(()) } else { Err(format!("There is no command “{about}”. “help” shows them all")) }
}

fn history(engine: &Engine, what: &str, out: &Output) -> Result<(), String> {
    if what == "clear" {
        engine.forget(None);
        out.text("Forgotten. The log is still there: “clear” empties it.");
        return Ok(());
    }
    let small = what.to_lowercase();
    let this = out.0.entry().input;
    let lines = engine.history(10_000).into_iter().filter(|l| *l != this && l.to_lowercase().contains(&small)).take(50);
    let items: Vec<Item> =
        lines.map(|l| item(format!("history:{l}"), l.clone(), "", Kind::History, 0, Action::Fill(l))).collect();
    match (items.is_empty(), what) {
        (false, _) => drop(out.block(Block::List(items))),
        (true, "") => out.text("Nothing yet."),
        (true, _) => out.text(&format!("No line with “{what}”.")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, State, config::Config, store::Memory};

    struct Other;
    impl Provider for Other {
        fn id(&self) -> &str {
            "other"
        }
        fn commands(&self) -> Vec<CommandInfo> {
            [("timer", "<time> [name]", "A countdown"), ("weather", "[city]", "Rain and temperature"), ("$", "<command>", "Shell")]
                .map(|(a, b, c)| CommandInfo { name: a.into(), usage: b.into(), about: c.into() })
                .into()
        }
        fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
            out.text(&call.line);
            Ok(())
        }
    }

    fn start() -> (Arc<Engine>, async_channel::Receiver<Event>) {
        let aliases = [("w", "weather oslo"), ("help2", "help"), ("tick", "timer 1m")].map(|(a, b)| (a.to_string(), b.to_string())).into();
        let config = Config { aliases, ..Config::default() };
        Engine::new(config, Arc::new(Memory::default()), vec![Arc::new(Commands::new()), Arc::new(Other)])
    }

    #[test]
    fn names_in_the_search() {
        let (engine, _events) = start();
        let find = |text: &str| -> Vec<(String, i32, Action)> { search(text, &engine).into_iter().map(|i| (i.title, i.score, i.action)).collect() };
        let run = |s: &str| Action::Run(s.into());
        assert_eq!(find("hel"), [("help".into(), START, run("help")), ("help2".into(), START, run("help2"))]);
        assert_eq!(find("help")[0], ("help".into(), EXACT, run("help")));
        assert_eq!(find("TI")[1], ("timer".into(), START, Action::Fill("timer ".into())));
        assert_eq!(find("timer 5m tea "), [("timer 5m tea".into(), EXACT, run("timer 5m tea"))]);
        assert_eq!(find("timer "), [("timer".into(), EXACT, Action::Fill("timer ".into()))]);
        assert_eq!(find("w oslo")[0].2, run("w oslo"));
        assert_eq!(find("rain"), [("weather".into(), ABOUT, run("weather"))]);
        for nothing in ["", " ", "$ help", "firefox", "helpx y", "ra"] {
            assert_eq!(find(nothing), [], "{nothing}");
        }
    }

    #[test]
    fn commands_run() {
        let (engine, _events) = start();
        let run = |line: &str| {
            let out = engine.launch(line, crate::Source::User, Default::default()).unwrap();
            let e = out.0.wait(std::time::Duration::from_secs(5)).unwrap();
            (e.state.clone(), e.text())
        };
        let (state, text) = run("help");
        assert!(state == State::Done && text.contains("\ntimer <time> [name]\n") && text.contains("clear"), "{text}");
        assert_eq!(run("help timer").1, "timer <time> [name]\nA countdown\nAliases that use it: tick");
        assert_eq!(run("help w").1, "“w” is short for: weather oslo");
        assert!(matches!(run("help nothing").0, State::Failed(e) if e.contains("no command “nothing”")));
        assert_eq!(run("history help w").1, "help w");
        assert_eq!(run("history nowhere").1, "No line with “nowhere”.");
        assert_eq!(run("clear").0, State::Done);
        assert_eq!(engine.log(None, 9), []);
        assert_eq!(run("history").1.lines().next(), Some("clear"));
        run("history clear");
        assert_eq!((engine.history(9).len(), run("history").1.as_str()), (0, "Nothing yet."));
    }
}
