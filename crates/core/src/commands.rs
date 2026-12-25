//! The launcher's own commands, and all command names as search results.
use crate::engine::only_the_user;
use crate::provider::{Call, CommandInfo, Output, Provider, Query};
use crate::settings::{self, Choice as Chosen, Loaded, Settings, keys};
use crate::theme::{self, Around};
use crate::{Action, Block, Choice, Engine, Entry, Icon, Item, Kind, Line, NAME, Source, Tone, config::Config, parse, paths, watch};
use serde_json::Value;
use std::sync::{Arc, Mutex, OnceLock, Weak};

/// Scores in the groups the apps use. An app that starts with the text comes before a command that does.
const EXACT: i32 = 1500;
const START: i32 = 790;
/// Words of its description come after everything that is found by name.
const ABOUT: i32 = 90;
/// What the log calls a message about the settings.
const SETTINGS: &str = "settings";

#[derive(Clone)]
pub struct Commands(Arc<Own>);

struct Own {
    engine: OnceLock<Weak<Engine>>,
    settings: Settings,
    /// Held while new settings are applied, so that the newest win.
    state: Mutex<State>,
}

struct State {
    loaded: Loaded,
    /// The mistakes that the log tells about. None before the first look.
    reported: Option<Vec<String>>,
}

impl Default for Commands {
    fn default() -> Commands {
        Commands::new(Settings::default())
    }
}

impl Commands {
    pub fn new(settings: Settings) -> Commands {
        let state = Mutex::new(State { loaded: settings.read(&Around::default()), reported: None });
        Commands(Arc::new(Own { engine: OnceLock::new(), settings, state }))
    }
    /// What to start the engine with.
    pub fn config(&self) -> Config {
        self.0.state.lock().unwrap().loaded.config.clone()
    }
}

impl Own {
    fn engine(&self) -> Result<Arc<Engine>, String> {
        self.engine.get().and_then(Weak::upgrade).ok_or_else(|| "The launcher is about to end".into())
    }

    /// Read the settings and tell everyone if they are different, or in any case. Mistakes go into the log once.
    fn apply(&self, engine: &Engine, in_any_case: bool) -> Vec<String> {
        let mut state = self.state.lock().unwrap();
        let loaded = self.settings.read(&engine.around());
        if in_any_case || loaded.config != *engine.config() {
            engine.set_config(loaded.config.clone());
        }
        let problems = loaded.problems.clone();
        if state.reported.as_ref() != Some(&problems) {
            self.report(engine, &problems);
            state.reported = Some(problems.clone());
        }
        state.loaded = loaded;
        problems
    }

    /// Say in the log what is wrong, in place of what it said before, also before a restart.
    fn report(&self, engine: &Engine, problems: &[String]) {
        let known = self.settings.notice();
        // The number can belong to something else after the log was cleared.
        let ours = |e: &Entry| Some(e.id) == known && e.input == SETTINGS && matches!(&e.source, Source::Plugin { id, .. } if id == NAME);
        if let Some(id) = known.filter(|id| engine.log(Some(id + 1), 1).iter().any(ours)) {
            engine.remove(id);
        }
        let lines = || problems.iter().map(|p| Line::toned(p, Tone::Warn)).collect();
        let new = (!problems.is_empty()).then(|| engine.notice(SETTINGS, lines()));
        if new != known
            && let Err(e) = self.settings.set_notice(new)
        {
            crate::complain(e);
        }
    }

    /// Change one setting, or let the files decide again with Null. `written` is how the user wrote the value, for the message when it doesn't fit.
    fn set(&self, engine: &Engine, name: &str, value: Value, written: &str) -> Result<(), String> {
        let choice = {
            let loaded = &self.state.lock().unwrap().loaded;
            let in_file = loaded.in_file.get(name);
            if keys::find(name).is_none() && !name.starts_with("searches.") {
                return Err(no_setting(name));
            }
            if value.is_null() {
                None
            } else {
                let value = settings::check(name, value, &loaded.themes, written)?;
                if loaded.doubtful.contains(name) {
                    return Err(format!(
                        "“{name}” stays off, because there is a mistake about it in {}. “config” shows it",
                        settings::FILE
                    ));
                }
                // What it is anyway needn't be remembered.
                let without = in_file.cloned().or_else(|| settings::default(name));
                (!keys::same(without.as_ref(), Some(&value))).then(|| Chosen { value, instead_of: in_file.cloned() })
            }
        };
        self.settings.choose_settings(vec![(name.into(), choice)])?;
        self.apply(engine, false);
        Ok(())
    }

    fn themes(&self) -> Vec<String> {
        self.state.lock().unwrap().loaded.themes.iter().map(|t| t.name.clone()).collect()
    }

    fn theme(&self, engine: &Engine, what: &str, out: &Output) -> Result<(), String> {
        let Loaded { themes, config, .. } = self.state.lock().unwrap().loaded.clone();
        if what.is_empty() {
            let items = themes.iter().map(|t| {
                let note = if t.name == config.theme.name { "In use" } else { t.about() };
                let run = Action::Run(format!("theme {}", t.name));
                item(format!("theme:{}", t.name), t.name.clone(), note, Kind::Command, 0, run)
            });
            out.block(Block::List(items.collect()));
            out.dim(&format!("Your own go into {}.", paths::short(&self.settings.folder().join("themes"))));
            return Ok(());
        }
        let name = what.to_lowercase().split_whitespace().collect::<Vec<_>>().join("-");
        if !themes.iter().any(|t| t.name == name) {
            let names: Vec<_> = themes.iter().map(|t| t.name.as_str()).collect();
            return Err(match parse::closest(&name, names.iter().copied()) {
                Some(c) => format!("There is no theme “{name}”. Did you mean “{c}”?"),
                None => format!("There is no theme “{name}”. There are: {}", theme::names(&themes)),
            });
        }
        only_the_user(out)?;
        self.set(engine, "theme", name.as_str().into(), &name)?;
        out.text(&format!("Theme is now {name}."));
        Ok(())
    }

    fn alias(&self, engine: &Engine, what: &str, out: &Output) -> Result<(), String> {
        let (all, own) = {
            let state = self.state.lock().unwrap();
            (state.loaded.config.aliases.clone(), state.loaded.own_aliases.clone())
        };
        if what.is_empty() {
            match all.is_empty() {
                true => out.text("There are none yet. This makes one: alias gs = $ git status"),
                false => drop(out.block(Block::Table {
                    head: vec!["Alias".into(), "Stands for".into()],
                    rows: all.into_iter().map(|(name, line)| vec![name, line]).collect(),
                })),
            }
            return Ok(());
        }
        let Some((name, line)) = what.split_once('=') else {
            let line = all
                .get(what)
                .ok_or_else(|| format!("There is no alias “{what}”. This makes one: alias {} = $ git status", parse::first_word(what).0))?;
            out.text(&format!("{what} = {line}"));
            return Ok(());
        };
        only_the_user(out)?;
        let (name, line) = (name.trim(), line.trim());
        if line.is_empty() {
            if !own.contains_key(name) {
                return Err(match all.contains_key(name) {
                    true => format!("“{name}” comes from {}, so it has to be removed there", settings::FILE),
                    false => format!("There is no alias “{name}”"),
                });
            }
            self.settings.choose_alias(name, None)?;
            self.apply(engine, false);
            out.text(&match engine.config().aliases.get(name) {
                Some(line) => format!("{name} = {line}, as {} says.", settings::FILE),
                None => format!("“{name}” is gone."),
            });
            return Ok(());
        }
        parse::alias(name, line)?;
        self.settings.choose_alias(name, Some(line))?;
        self.apply(engine, false);
        out.text(&format!("{name} = {line}"));
        if engine.commands().iter().any(|c| c.name == name) {
            out.dim(&format!("It hides the command “{name}”. “alias {name} =” removes it."));
        }
        Ok(())
    }

    fn config(&self, engine: &Engine, what: &str, out: &Output) -> Result<(), String> {
        let problems = match what {
            "" => self.state.lock().unwrap().loaded.problems.clone(),
            "reload" => self.apply(engine, true),
            other => return Err(format!("“config” knows only “reload”, not “{other}”")),
        };
        let c = engine.config();
        let file = self.settings.folder().join(settings::FILE);
        out.text(&match file.exists() {
            true => format!("Settings from {}", paths::short(&file)),
            false => format!("There is no {} yet, so nothing is changed there.", paths::short(&file)),
        });
        let mut c = (*c).clone();
        let mut rows: Vec<Vec<String>> = keys::KEYS.iter().map(|k| vec![k.name.into(), k.shown(&k.get(&mut c))]).collect();
        rows.extend(c.searches.iter().map(|(name, address)| vec![format!("{}.{name}", settings::SEARCHES), address.clone()]));
        rows.push(vec!["aliases".into(), c.aliases.len().to_string()]);
        out.block(Block::Table { head: vec!["Setting".into(), "Value".into()], rows });
        if !problems.is_empty() {
            out.block(Block::Text(problems.iter().map(|p| Line::toned(p, Tone::Warn)).collect()));
        }
        Ok(())
    }
}

impl Provider for Commands {
    fn id(&self) -> &str {
        "core"
    }

    fn start(&self, engine: Weak<Engine>) {
        let _ = self.0.engine.set(engine.clone());
        let Some(e) = engine.upgrade() else { return };
        let own = self.0.clone();
        e.on_reload(move || {
            let problems = own.apply(&*own.engine()?, true);
            if problems.is_empty() { Ok(()) } else { Err(format!("{}\nEverything else applies.", problems.join("\n"))) }
        });
        // A provider that started earlier may have found out already what a theme can follow.
        if e.around() != Around::default() {
            self.0.apply(&e, false);
        }
        let own = self.0.clone();
        e.on_setting(move |name, value| {
            let written = value.to_string();
            own.set(&*own.engine()?, name, value, &written)
        });
        let (own, asked) = (self.0.clone(), self.0.clone());
        let changed = move || own.engine().map(|e| own.apply(&e, false)).is_ok();
        if let Err(e) = watch::folders("settings", move || asked.settings.watched(), changed) {
            crate::complain(format!("changes of the settings can't be noticed: {e}"));
        }
    }

    fn commands(&self) -> Vec<CommandInfo> {
        [
            ("help", "[command]", "Everything you can type"),
            ("theme", "[name]", "Change the colours"),
            ("alias", "[name] [= line]", "Short names for longer lines"),
            ("history", "[text]", "Lines you typed before. “history clear” forgets them"),
            ("clear", "", "Empty the log, on the disk too"),
            ("config", "[reload]", "The settings, and what is wrong with them"),
        ]
        .map(|(name, usage, about)| CommandInfo { name: name.into(), usage: usage.into(), about: about.into() })
        .into()
    }

    fn search(&self, query: &Query) -> Vec<Item> {
        let Ok(engine) = self.0.engine() else { return vec![] };
        let mut out = search(&query.text, &engine);
        // Names of themes to complete "theme ro".
        let (word, start) = parse::first_word(&query.text);
        if word == "theme" && !engine.config().aliases.contains_key(word) && query.text.trim_start().len() > word.len() {
            let (themes, start) = (self.0.themes(), start.trim());
            let known = start.is_empty() || themes.iter().any(|t| t == start);
            for t in themes.iter().filter(|t| t.starts_with(start) && *t != start) {
                let line = format!("theme {t}");
                let score = if known { EXACT - 1 } else { EXACT + 1 };
                let matched = (0..("theme ".len() + start.chars().count()) as u32).collect();
                let item = item(format!("theme:{t}"), line.clone(), "Change the colours", Kind::Command, score, Action::Run(line));
                out.push(Item { matched, ..item });
            }
        }
        out
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let (engine, rest) = (self.0.engine()?, call.rest.trim());
        match call.name.as_str() {
            "help" => help(&engine, rest, out),
            "theme" => self.0.theme(&engine, rest, out),
            "alias" => self.0.alias(&engine, rest, out),
            "history" => history(&engine, rest, out),
            "clear" => {
                out.forget();
                engine.clear();
                Ok(())
            }
            "config" => self.0.config(&engine, rest, out),
            other => Err(format!("“{other}” isn't ready yet")),
        }
    }
}

fn no_setting(name: &str) -> String {
    let all = || keys::KEYS.iter().map(|k| k.name);
    // “idle” is enough to find “wallpaper.idle”.
    let last = all().filter(|n| n.rsplit('.').next() == Some(name)).collect::<Vec<_>>();
    match if last.is_empty() { parse::closest(name, all()).into_iter().collect() } else { last }.as_slice() {
        [] => format!("There is no setting “{}”. “config” shows them all", keys::short(name)),
        near => format!("There is no setting “{}”. Did you mean “{}”?", keys::short(name), near.join("” or “")),
    }
}

fn item(id: String, title: String, subtitle: &str, kind: Kind, score: i32, action: Action) -> Item {
    let icon = Icon::Builtin(if kind == Kind::History { "history" } else { "command" }.into());
    Item {
        id,
        title,
        subtitle: subtitle.into(),
        icon,
        kind,
        matched: vec![],
        score,
        action,
        more: vec![],
        choice: Default::default(),
        provider: String::new(),
    }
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
            // One that takes nothing doesn't fit: “poweroff now” is a question of its provider, which has its own row. Plugins often don't say
            // what their commands take.
            let fits = rest.is_empty() || !c.usage.is_empty() || *alias || engine.runs(&c.name) == Some(crate::PLUGINS);
            // The command is known, so this line is the best answer there is.
            if c.name == word && fits {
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
        } else if !alias
            && typed.chars().count() > 3
            && c.about.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(&typed))
        {
            ABOUT
        } else {
            continue;
        };
        let (matched, choice) = if score == ABOUT { (vec![], Choice::ByHand) } else { (letters(word), Choice::Free) };
        out.push(Item { matched, choice, ..item(id, c.name.clone(), &c.about, Kind::Command, score, enter(c)) });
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
        if c.name == "history" {
            out.dim("A line that starts with a space runs, but isn't kept: not here, and not in the log once the launcher has restarted.");
            out.dim(
                "The same goes for a line with something in it that is no command. It may be a password that was meant for another window.",
            );
        }
        if c.name == "clear" {
            out.dim("The lines you typed are still in the history: “history clear” forgets them.");
        }
        if c.name == "clipboard" {
            out.dim("Passwords stay out only when the program they come from marks them as secret. Some password managers don't.");
        }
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
    let items: Vec<Item> = lines.map(|l| item(format!("history:{l}"), l.clone(), "", Kind::History, 0, Action::Fill(l))).collect();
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
    use crate::testing::Folder;
    use crate::{EntryId, Event, State, store::Memory};
    use std::fs;
    use std::time::{Duration, Instant};

    struct Other;
    impl Provider for Other {
        fn id(&self) -> &str {
            "other"
        }
        fn commands(&self) -> Vec<CommandInfo> {
            [
                ("timer", "<time> [name]", "A countdown"),
                ("weather", "[city]", "Rain and temperature"),
                ("$", "<command>", "Shell"),
                ("poweroff", "", "Switch the computer off"),
            ]
            .map(|(a, b, c)| CommandInfo { name: a.into(), usage: b.into(), about: c.into() })
            .into()
        }
        fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
            out.text(&call.line);
            Ok(())
        }
    }

    struct Plugins;
    impl Provider for Plugins {
        fn id(&self) -> &str {
            "plugins"
        }
        fn commands(&self) -> Vec<CommandInfo> {
            vec![CommandInfo { name: "feed".into(), usage: String::new(), about: String::new() }]
        }
    }

    /// A launcher with its settings in a folder of its own.
    fn start() -> (Folder, Arc<Engine>, async_channel::Receiver<Event>, Commands) {
        let dir = Folder::new();
        fs::create_dir(dir.0.join("config")).unwrap();
        write(&dir, "[aliases]\nw = 'weather oslo'\nhelp2 = 'help'\ntick = 'timer 1m'\n");
        let commands = Commands::new(Settings::new(vec![dir.0.join("config")], dir.0.join("state")));
        let (engine, events) = Engine::new(
            commands.config(),
            Arc::new(Memory::default()),
            vec![Arc::new(commands.clone()), Arc::new(Other), Arc::new(Plugins)],
        );
        (dir, engine, events, commands)
    }
    /// In one step, as most editors save. `fs::write` empties the file first, and the launcher may read it in just that moment.
    fn write(dir: &Folder, text: &str) {
        fs::write(dir.0.join("new.toml"), text).unwrap();
        fs::rename(dir.0.join("new.toml"), dir.0.join("config/config.toml")).unwrap();
    }
    fn run(engine: &Arc<Engine>, line: &str) -> (State, String) {
        let out = engine.launch(line, crate::Source::User, Default::default()).unwrap();
        let e = out.0.wait(Duration::from_secs(5)).unwrap();
        (e.state.clone(), e.text())
    }
    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(10), "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn names_in_the_search() {
        let (_dir, engine, _events, _) = start();
        let find = |text: &str| -> Vec<(String, i32, Action)> {
            search(text, &engine).into_iter().map(|i| (i.title, i.score, i.action)).collect()
        };
        let run = |s: &str| Action::Run(s.into());
        assert_eq!(find("hel"), [("help".into(), START, run("help")), ("help2".into(), START, run("help2"))]);
        assert_eq!(find("help")[0], ("help".into(), EXACT, run("help")));
        assert_eq!(find("TI")[1], ("timer".into(), START, Action::Fill("timer ".into())));
        assert_eq!(find("timer 5m tea "), [("timer 5m tea".into(), EXACT, run("timer 5m tea"))]);
        assert_eq!(find("timer "), [("timer".into(), EXACT, Action::Fill("timer ".into()))]);
        assert_eq!(find("w oslo")[0].2, run("w oslo"));
        assert_eq!(find("rain"), [("weather".into(), ABOUT, run("weather"))]);
        // Commands that take nothing.
        assert_eq!((find("poweroff now"), find("poweroff ")[0].2.clone()), (vec![], run("poweroff")));
        assert_eq!(find("feed now")[0].2, run("feed now"), "a plugin may not have said what its command takes");
        let choice = |text: &str| search(text, &engine)[0].choice;
        assert_eq!([choice("rain"), choice("weat")], [Choice::ByHand, Choice::Free], "a word of the description is no reason to run it");
        for nothing in ["", " ", "$ help", "firefox", "helpx y", "ra"] {
            assert_eq!(find(nothing), [], "{nothing}");
        }
    }

    #[test]
    fn commands_run() {
        let (_dir, engine, _events, _) = start();
        let run = |line: &str| run(&engine, line);
        let (state, text) = run("help");
        assert!(state == State::Done && text.contains("\ntimer <time> [name]\n") && text.contains("clear"), "{text}");
        assert_eq!(run("help timer").1, "timer <time> [name]\nA countdown\nAliases that use it: tick");
        assert_eq!(run("help w").1, "“w” is short for: weather oslo");
        assert!(matches!(run("help nothing").0, State::Failed(e) if e.contains("no command “nothing”")));
        assert!(
            run("help history").1.contains("“history clear” forgets them") && run("help clear").1.contains("“history clear” forgets them")
        );
        assert_eq!(run("history help w").1, "help w");
        assert_eq!(run("history nowhere").1, "No line with “nowhere”.");
        assert_eq!(run("clear").0, State::Done);
        assert_eq!(engine.log(None, 9), []);
        assert_eq!(run("history").1.lines().next(), Some("clear"));
        run("history clear");
        assert_eq!((engine.history(9).len(), run("history").1.as_str()), (0, "Nothing yet."));
    }

    /// The desktop and the wallpaper have a thread each, and both can change at the same moment.
    #[test]
    fn the_last_change_around_wins() {
        let (_dir, engine, _events, _commands) = start();
        assert_eq!(run(&engine, "theme wallpaper auto").1, "Theme is now wallpaper-auto.");
        for round in 1..=40u32 {
            let pair = |n: u32| {
                [false, true].map(|light| theme::Theme { light, bg: round << 8 | n << 1 | light as u32, ..theme::Theme::plain(light) })
            };
            let (light, both) = (round % 2 == 0, std::sync::Barrier::new(2));
            std::thread::scope(|s| {
                s.spawn(|| {
                    both.wait();
                    [!light, light].into_iter().for_each(|light| engine.surround(|around| around.light = light));
                });
                s.spawn(|| {
                    both.wait();
                    [1, 2].into_iter().for_each(|n| engine.surround(|around| around.wallpaper = Some(Box::new(pair(n)))));
                });
            });
            let theme = engine.config().theme.clone();
            assert_eq!((theme.light, theme.bg), (light, pair(2)[light as usize].bg), "round {round}");
        }
    }

    #[test]
    fn themes_and_aliases() {
        let (_dir, engine, _events, commands) = start();
        let run = |line: &str| run(&engine, line);
        let list = run("theme").1;
        assert!(list.starts_with("gruvbox\ngruvbox-light\ngruvbox-auto\nnord\n"), "{list}");
        assert_eq!(run("theme Gruvbox Light").1, "Theme is now gruvbox-light.");
        assert!(engine.config().theme.light);
        assert!(run("theme nrod").1.contains("Did you mean “nord”?"));

        // One that follows the desktop changes with it, and the others don't.
        let light = |light| engine.surround(|around| around.light = light);
        light(true);
        assert_eq!(run("theme nord auto").1, "Theme is now nord-auto.");
        assert!(engine.config().theme.light);
        light(false);
        assert!(!engine.config().theme.light);
        assert_eq!(run("theme gruvbox light").0, State::Done);

        // What an alias stands for is taken as it is written.
        assert_eq!(run("alias both = help w && timer 1 | $ cat 'x").0, State::Done);
        assert_eq!(engine.config().aliases["both"], "help w && timer 1 | $ cat 'x");
        assert_eq!(run("alias t = timer 5m").1, "t = timer 5m");
        assert_eq!(run("t tea").1, "timer 5m tea");
        assert!(run("alias timer = timer 9m").1.contains("hides the command"));
        assert_eq!(run("timer tea").1, "timer 9m tea");
        assert_eq!(run("alias timer =").1, "“timer” is gone.");
        assert_eq!(run("alias t").1, "t = timer 5m");
        for (line, part) in [
            ("alias w =", "config.toml"),
            ("alias q =", "no alias “q”"),
            ("alias q", "This makes one"),
            ("alias a b = c", "can't be the name"),
            ("alias q = a |", "after the last"),
            ("alias q = q", "itself"),
            ("tmier 5m", "Did you mean “timer”?"),
            ("config x", "only “reload”"),
        ] {
            let (state, text) = run(line);
            assert!(matches!(state, State::Failed(_)) && text.contains(part), "{line}: {text}");
        }
        assert!(run("alias").1.contains("w\tweather oslo"));
        let config = run("config").1;
        assert!(config.contains("theme\tgruvbox-light"));
        for key in keys::top() {
            assert!(config.lines().any(|l| l.starts_with(key)), "“config” doesn't show {key}");
        }

        let titles = |text: &str| -> Vec<String> {
            let mut all = commands.search(&Query::new(text));
            all.sort_by_key(|i| -i.score);
            all.into_iter().map(|i| i.title).collect()
        };
        assert_eq!(titles("theme ro"), ["theme rose-pine", "theme rose-pine-light", "theme rose-pine-auto", "theme ro"]);
        assert_eq!(titles("theme nord"), ["theme nord", "theme nord-light", "theme nord-auto"]);
        // Short words are in too many descriptions.
        assert_eq!((titles("the"), titles("colo")), (vec!["theme".to_string()], vec!["theme".to_string()]));
    }

    /// A part of the launcher with a command that changes a setting: “switch clipboard on”.
    struct Switch(&'static str, OnceLock<Weak<Engine>>, Mutex<Vec<bool>>);
    impl Provider for Switch {
        fn id(&self) -> &str {
            self.0
        }
        fn start(&self, engine: Weak<Engine>) {
            let _ = self.1.set(engine);
        }
        fn configure(&self, config: &Arc<Config>) {
            self.2.lock().unwrap().push(config.clipboard);
        }
        fn commands(&self) -> Vec<CommandInfo> {
            vec![CommandInfo { name: format!("{}-switch", self.0), usage: "<setting>".into(), about: String::new() }]
        }
        fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
            self.1.get().unwrap().upgrade().unwrap().set_setting(&call.args[0], call.args[1] == "on", crate::By::Command(out))
        }
    }

    #[test]
    fn other_parts_change_settings() {
        let dir = Folder::new();
        fs::create_dir(dir.0.join("config")).unwrap();
        write(&dir, "");
        let commands = Commands::new(Settings::new(vec![dir.0.join("config")], dir.0.join("state")));
        let (own, plugins) =
            (Arc::new(Switch("own", OnceLock::new(), Mutex::default())), Arc::new(Switch("plugins", OnceLock::new(), Mutex::default())));
        let providers: Vec<Arc<dyn Provider>> = vec![Arc::new(commands.clone()), own.clone(), plugins, Arc::new(Other)];
        let (engine, _events) = Engine::new(commands.config(), Arc::new(Memory::default()), providers);
        let from = |line: &str, source: crate::Source| {
            engine.launch(line, source, Default::default()).unwrap().0.wait(Duration::from_secs(5)).unwrap().state.clone()
        };
        // Only the user, whatever the setting is, and whoever runs the command.
        let plugin = || crate::Source::Plugin { id: "x".into(), why: String::new() };
        for (line, source) in [
            ("own-switch clipboard on", plugin()),
            ("own-switch clipboard on", crate::Source::Timer),
            ("plugins-switch clipboard on", crate::Source::User),
            ("theme nord", plugin()),
            ("alias x = $ y", plugin()),
        ] {
            assert!(matches!(from(line, source), State::Failed(e) if e.contains("not a plugin")), "{line}");
        }
        assert_eq!((engine.config(), dir.0.join("state/chosen.json").exists()), (Arc::new(Config::default()), false));
        assert_eq!(from("own-switch clipboard on", crate::Source::User), State::Done);
        assert_eq!((engine.config().clipboard, own.2.lock().unwrap().last()), (true, Some(&true)), "everybody knows when it returns");

        // From a page, and the way back.
        engine.set_setting("wallpaper.idle", 60, crate::By::Page).unwrap();
        engine.set_setting("searches.gh", "https://a.example/%s", crate::By::Page).unwrap();
        engine.set_setting("calendar.sources", vec!["~/a.ics"], crate::By::Page).unwrap();
        let c = engine.config();
        assert_eq!((c.wallpaper.idle, c.searches.len(), c.calendar.sources.len()), (60, 4, 1));
        for name in ["wallpaper.idle", "searches.gh", "calendar.sources"] {
            engine.set_setting(name, Value::Null, crate::By::Page).unwrap();
        }
        let c = engine.config();
        assert_eq!((c.wallpaper.idle, c.searches.len(), c.calendar.sources.len()), (300, 3, 0));
        for (name, value, part) in [
            ("idle", Value::from(5), "Did you mean “wallpaper.idle”?"),
            ("clipbord", true.into(), "no setting “clipbord”"),
            ("clipbord", Value::Null, "Did you mean “clipboard”?"),
            ("clipboard", 1.into(), "“clipboard” must be true or false, not 1"),
            ("searches.a b", "https://a.example/%s".into(), "can't be the name"),
            ("commands_off", vec!["config"].into(), "without help, config"),
        ] {
            let e = engine.set_setting(name, value, crate::By::Page).unwrap_err();
            assert!(e.contains(part), "{name}: {e}");
        }

        // The file has the last word, and nothing is switched on that it may have meant to be off.
        write(&dir, "clipboard = false");
        until("off", || !engine.config().clipboard);
        write(&dir, "clipboard = fasle");
        until("a mistake", || commands.0.state.lock().unwrap().loaded.problems.len() == 1);
        assert!(engine.set_setting("clipboard", true, crate::By::Page).unwrap_err().contains("stays off, because there is a mistake"));

        // A command that is off is nobody's, not even another one's with the same name.
        let known = |name: &str| engine.commands().iter().any(|c| c.name == name);
        assert!(known("timer") && known("theme"));
        engine.set_setting("commands_off", vec!["timer", "theme"], crate::By::Page).unwrap();
        assert!(!known("timer") && !known("theme") && known("config"));
        assert!(matches!(from("timer 5m", crate::Source::User), State::Failed(_)));
        engine.set_setting("commands_off", Value::Null, crate::By::Page).unwrap();
        assert!(known("timer"));
    }

    #[test]
    fn settings_are_followed() {
        let (dir, engine, events, _) = start();
        let theme = |name: &'static str| {
            let engine = engine.clone();
            until(name, move || engine.config().theme.name == name)
        };
        write(&dir, "theme = 'nord'\nglas = 1");
        theme("nord");
        until("a notice", || {
            engine.log(None, 9).iter().any(|e| e.text().contains("line 2: “glas” isn't a setting. Did you mean “glass”?"))
        });
        // As NixOS and most editors do it: another file takes the place, here a link.
        let real = dir.0.join("elsewhere");
        fs::create_dir(&real).unwrap();
        fs::write(real.join("a.toml"), "theme = 'rose-pine'").unwrap();
        std::os::unix::fs::symlink(real.join("a.toml"), dir.0.join("config/new")).unwrap();
        fs::rename(dir.0.join("config/new"), dir.0.join("config/config.toml")).unwrap();
        theme("rose-pine");
        // The file behind the link is edited.
        fs::write(real.join("a.toml"), "theme = 'dusk'").unwrap();
        theme("gruvbox");
        // The missing theme appears, in a folder that wasn't there.
        fs::create_dir(dir.0.join("config/themes")).unwrap();
        fs::write(dir.0.join("config/themes/dusk.toml"), "base = 'nord'").unwrap();
        theme("dusk");
        // The whole folder goes and comes back.
        fs::rename(dir.0.join("config"), dir.0.join("away")).unwrap();
        theme("gruvbox");
        fs::rename(dir.0.join("away"), dir.0.join("config")).unwrap();
        theme("dusk");

        // Reading them again on request tells everyone, and says what is wrong.
        while events.try_recv().is_ok() {}
        assert_eq!(engine.reload(), Ok(()));
        assert!(std::iter::from_fn(|| events.try_recv().ok()).any(|e| matches!(e, Event::Config(_))));
        fs::write(real.join("a.toml"), "theme = 'dusk'\nresults = 'x'").unwrap();
        let said = engine.reload().unwrap_err();
        assert!(said.contains("line 2") && said.ends_with("Everything else applies."), "{said}");
        let notices = |e: &Engine| e.log(None, 99).iter().filter(|e| e.text().contains("“results”")).count();
        engine.reload().unwrap_err();
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(notices(&engine), 1);
        let messages = |e: &Engine| e.log(None, 99).iter().filter(|e| e.input == SETTINGS).map(Entry::text).collect::<Vec<_>>();
        assert_eq!(messages(&engine).len(), 1, "it takes the place of the first one");
        // Another run with the same log.
        let again = Commands::new(Settings::new(vec![dir.0.join("config")], dir.0.join("state")));
        again.0.apply(&engine, false);
        assert_eq!((notices(&engine), messages(&engine).len()), (1, 1));
        fs::write(real.join("a.toml"), "theme = 'dusk'").unwrap();
        let after = Commands::new(Settings::new(vec![dir.0.join("config")], dir.0.join("state")));
        after.0.apply(&engine, false);
        assert_eq!(messages(&engine), [""; 0]);
        let ids: Vec<EntryId> = engine.log(None, 99).iter().map(|e| e.id).collect();
        assert!(ids.is_sorted_by(|a, b| a > b));
    }

    #[test]
    fn a_crash_over_the_settings() {
        struct Picky;
        impl Provider for Picky {
            fn id(&self) -> &str {
                "picky"
            }
            fn configure(&self, config: &Arc<Config>) {
                assert_ne!(config.theme.name, "nord", "on purpose");
            }
        }
        struct Next(Mutex<std::sync::mpsc::Sender<String>>);
        impl Provider for Next {
            fn id(&self) -> &str {
                "next"
            }
            fn configure(&self, config: &Arc<Config>) {
                self.0.lock().unwrap().send(config.theme.name.clone()).unwrap();
            }
        }
        let dir = Folder::new();
        fs::create_dir(dir.0.join("config")).unwrap();
        let (tell, told) = std::sync::mpsc::channel();
        let next = || told.recv_timeout(Duration::from_secs(5)).expect("the thread that watches the settings is gone");
        let run = || {
            let commands = Commands::new(Settings::new(vec![dir.0.join("config")], dir.0.join("state")));
            let providers: Vec<Arc<dyn Provider>> =
                vec![Arc::new(commands.clone()), Arc::new(Picky), Arc::new(Next(Mutex::new(tell.clone())))];
            Engine::new(commands.config(), Arc::new(Memory::default()), providers)
        };
        write(&dir, "theme = 'gruvbox-light'");
        let (engine, _events) = run();
        assert_eq!(next(), "gruvbox-light");
        for theme in ["nord", "rose-pine"] {
            write(&dir, &format!("theme = '{theme}'"));
            until(theme, || engine.config().theme.name == theme);
            assert_eq!(next(), theme);
        }
        // The same settings when the launcher starts.
        write(&dir, "theme = 'nord'");
        assert_eq!(next(), "nord");
        let _second = run();
        assert_eq!(next(), "nord");
    }
}
