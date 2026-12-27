//! The launcher's own commands, and all command names as search results.
mod change;
mod font;
mod help;
mod page;
mod status;

use crate::engine::only_the_user;
use crate::provider::{Call, CommandInfo, Found, Output, Provider, Query};
use crate::saved::undo::Keep;
use crate::settings::{self, Loaded, Settings, keys};
use crate::theme::{self, Around};
use crate::{Action, Activation, Block, Choice, Engine, Entry, Icon, Item, Kind, Line, NAME, PageEvent, Source, Tone};
use crate::{config::Config, parse, paths, saved, watch};
use std::path::Path;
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
    /// What “undo” takes back, the newest last. Only as long as the launcher runs.
    before: Mutex<Vec<change::Before>>,
    page: page::Settings,
    lines: status::Lines,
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
        Commands(Arc::new(Own {
            engine: OnceLock::new(),
            settings,
            state,
            before: Mutex::default(),
            page: Default::default(),
            lines: Default::default(),
        }))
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
        self.settings.forget(&loaded);
        if in_any_case || loaded.config != *engine.config() {
            engine.set_config(loaded.config.clone());
        }
        let problems = loaded.problems.clone();
        if state.reported.as_ref() != Some(&problems) {
            self.report(engine, &problems);
            state.reported = Some(problems.clone());
        }
        state.loaded = loaded;
        drop(state);
        self.redraw(engine);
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
        let trouble = match problems.len() {
            0 => None,
            1 => Some("There is a mistake in the settings. “config” shows it".into()),
            n => Some(format!("There are {n} mistakes in the settings. “config” shows them")),
        };
        // Another mistake may have the same words, and whoever has seen the first one doesn't know of this one.
        engine.trouble(SETTINGS, None);
        engine.trouble(SETTINGS, trouble.map(|text| Line::toned(&text, Tone::Warn)));
        let lines = || problems.iter().map(|p| Line::toned(p, Tone::Warn)).collect();
        let new = (!problems.is_empty()).then(|| engine.notice(SETTINGS, lines()));
        if new != known
            && let Err(e) = self.settings.set_notice(new)
        {
            crate::complain(e);
        }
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
        self.set(engine, "theme", name.as_str().into(), &name, false)?;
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
            self.set_alias(engine, name, None)?;
            out.text(&match engine.config().aliases.get(name) {
                Some(line) => format!("{name} = {line}, as {} says.", settings::FILE),
                None => format!("“{name}” is gone."),
            });
            return Ok(());
        }
        parse::alias(name, line)?;
        self.set_alias(engine, name, Some(line))?;
        out.text(&format!("{name} = {line}"));
        if engine.commands().iter().any(|c| c.name == name) {
            out.dim(&format!("It hides the command “{name}”. “alias {name} =” removes it."));
        }
        Ok(())
    }
}

impl Provider for Commands {
    fn id(&self) -> &str {
        saved::ID
    }

    fn save(&self, folder: &Path) -> Result<Option<String>, String> {
        saved::own::save(&self.0.settings, &*self.0.engine()?, folder)
    }
    fn look(&self, folder: &Path) -> Result<Vec<Found>, String> {
        saved::own::look(&self.0.settings, &*self.0.engine()?, folder)
    }
    fn restore(&self, folder: &Path, wanted: &[String], keep: &Keep) -> Result<Option<String>, String> {
        saved::own::restore(&self.0.settings, &*self.0.engine()?, folder, wanted, keep)
    }
    fn undo(&self, from: &Path, keep: &Keep) -> Result<Option<String>, String> {
        saved::own::undo(&self.0.settings, &*self.0.engine()?, from, keep)
    }

    fn start(&self, engine: Weak<Engine>) {
        let _ = self.0.engine.set(engine.clone());
        let Some(e) = engine.upgrade() else { return };
        self.0.settings.forget(&self.0.state.lock().unwrap().loaded);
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
            own.set(&*own.engine()?, name, value, &written, false)
        });
        let own = self.0.clone();
        e.on_restored(move || own.restored());
        let own = self.0.clone();
        e.on_lines(move || own.lines_changed());
        let (own, asked) = (self.0.clone(), self.0.clone());
        let changed = move || own.engine().map(|e| own.apply(&e, false)).is_ok();
        if let Err(e) = watch::folders("settings", move || asked.settings.watched(), changed) {
            crate::complain(format!("changes of the settings can't be noticed: {e}"));
        }
    }

    fn commands(&self) -> Vec<CommandInfo> {
        [
            ("help", "[<command> | <what it does>]", "Everything you can type, and what does what: help louder"),
            ("theme", "[name]", "Change the colours"),
            ("alias", "[name] [= line]", "Short names for longer lines"),
            ("history", "[text]", "Lines you typed before. “history clear” forgets them"),
            ("clear", "", "Empty the log, on the disk too"),
            ("config", "[<setting> [<value>] | reset <setting> | reload]", "See and change the settings: config glass 0.2"),
            ("settings", "[<words>]", "All settings on a page"),
            ("font", "[<name> | sans <name> | size <0.8 to 1.5> | reset]", "Which fonts there are, and which one to use"),
            (status::COMMAND, "", "The lines of all plugins, and what has failed"),
            ("undo", "", "Take back the last change of a setting or an alias"),
            ("echo", "<text>", "Show this text, or give it to the command after a |: echo hello | speak"),
        ]
        .map(|(name, usage, about)| CommandInfo { name: name.into(), usage: usage.into(), about: about.into() })
        .into()
    }

    fn search(&self, query: &Query) -> Vec<Item> {
        let Ok(engine) = self.0.engine() else { return vec![] };
        let mut out = search(&query.text, &engine);
        let (word, rest) = parse::first_word(&query.text);
        if !engine.config().aliases.contains_key(word) {
            out.extend(self.0.complete(&query.text));
            if word == "help" && !rest.is_empty() {
                out.extend(help::while_typed(&engine.commands(), &rest.to_lowercase(), EXACT - 1));
            }
        }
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

    fn private(&self, command: &str) -> bool {
        // A plugin may show what came from a private line, and the window keeps that off the disk too.
        change::secret(command) || parse::first_word(command).0 == status::COMMAND
    }

    /// For a command that is switched off.
    fn hint(&self, line: &str) -> Option<String> {
        let (word, config) = (parse::first_word(line).0, self.0.engine().ok()?.config());
        config.commands_off.iter().any(|c| c == word).then(|| help::off(word))
    }

    fn page_event(&self, page: u64, event: PageEvent, activation: &Activation) {
        match self.0.engine() {
            Ok(engine) if page == status::ID => self.0.lines_event(&engine, event, activation),
            _ => self.0.page_event(page, event),
        }
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let (engine, rest) = (self.0.engine()?, call.rest.trim());
        match call.name.as_str() {
            "help" => help::help(&engine, rest, out),
            "theme" => self.0.theme(&engine, rest, out),
            "alias" => self.0.alias(&engine, rest, out),
            "history" => history(&engine, rest, out),
            "clear" => {
                out.forget();
                engine.clear();
                Ok(())
            }
            "config" => self.0.config(&engine, rest, out),
            "settings" => {
                only_the_user(out)?;
                self.0.settings_page(&engine, rest, call.activation.press);
                Ok(())
            }
            "font" => self.0.font(&engine, rest, out),
            status::COMMAND => {
                self.0.status(&engine, call.activation.press, out);
                Ok(())
            }
            "undo" => self.0.undo(&engine, out),
            "echo" => {
                // As in a shell: the quotes aren't part of the text. But an apostrophe is.
                match (rest, &call.input) {
                    ("", Some(text)) => out.text(text),
                    _ => out.text(&parse::words(rest).map_or(rest.to_string(), |words| words.join(" "))),
                }
                Ok(())
            }
            other => Err(format!("“{other}” isn't ready yet")),
        }
    }
}

fn no_setting(name: &str) -> String {
    let all = || keys::all().map(|k| k.name);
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
        } else if !alias && typed.chars().count() > 3 && help::says(c, &typed) {
            ABOUT
        } else {
            continue;
        };
        let (score, matched, choice) = match score {
            ABOUT => (ABOUT, vec![], Choice::ByHand),
            // It came later than the others, and Enter after “st” still does what it did before.
            START if !alias && c.name == status::COMMAND => (START - 1, letters(word), Choice::ByHand),
            score => (score, letters(word), Choice::Free),
        };
        out.push(Item { matched, choice, ..item(id, c.name.clone(), &c.about, Kind::Command, score, enter(c)) });
    }
    out.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.cmp(&b.title)));
    out
}

fn letters(word: &str) -> Vec<u32> {
    (0..word.chars().count() as u32).collect()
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
pub mod tests {
    use super::*;
    use crate::testing::Folder;
    use crate::{EntryId, Event, State, store::Memory};
    use serde_json::Value;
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
    pub fn start() -> (Folder, Arc<Engine>, async_channel::Receiver<Event>, Commands) {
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
    pub fn run(engine: &Arc<Engine>, line: &str) -> (State, String) {
        let out = engine.launch(line, crate::Source::User, Default::default()).unwrap();
        let e = out.0.wait(Duration::from_secs(5)).unwrap();
        (e.state.clone(), e.text())
    }
    pub fn until(what: &str, mut done: impl FnMut() -> bool) {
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
        assert_eq!([choice("st"), choice("statu"), choice("status")], [Choice::ByHand, Choice::ByHand, Choice::Free]);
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
    fn a_key_never_becomes_an_alias_or_a_setting() {
        let (dir, engine, _events, _commands) = start();
        for line in [
            "codes add otpauth://totp/a?secret=b", "HXDMVJECJJWSRB3H", "help | copy otpauth://totp/a",
            "config calendar.sources https://a.example/key", "feeds add https://ada:hunter2@a.example",
        ] {
            let (state, text) = run(&engine, &format!("alias x = {line}"));
            assert!(state != State::Done && text.contains("private") && !text.contains(line), "{line}: {text}");
            assert!(engine.secret(&format!("alias x = {line}")) && engine.history(9).is_empty(), "{line}");
        }
        assert!(!engine.config().aliases.contains_key("x"));
        for line in [
            "font.mono HXDMVJECJJWSRB3H", "files.folders + ~/HXDMVJECJJWSRB3H", "searches.x https://a.example/HXDMVJECJJWSRB3H?q=%s",
            "searches.x https://ada:hunter2@a.example/?q=%s",
        ] {
            let (state, _) = run(&engine, &format!("config {line}"));
            assert!(matches!(&state, State::Failed(e) if e.contains("looks like a key")), "{line}: {state:?}");
        }
        assert!(
            !fs::read_dir(dir.0.join("state")).into_iter().flatten().flatten().any(|f| fs::read(f.path()).is_ok_and(|t| !t.is_empty()))
        );
        assert_eq!(run(&engine, "alias x = help w").0, State::Done);
        // A line for the shell can have a password. The line that says so is private all the same.
        let line = "alias y = $ curl https://ada:hunter2@a.example";
        assert!(run(&engine, line).0 == State::Done && engine.config().aliases["y"].ends_with("@a.example"));
        assert!(engine.secret(line) && !engine.keeps(line) && engine.keeps("y"));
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
            ("config x", "no setting “x”"),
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

    #[test]
    fn one_setting() {
        let (dir, engine, _events, commands) = start();
        let run_line = run;
        let run = |line: &str| {
            let (state, text) = run_line(&engine, line);
            assert_eq!(state, State::Done, "{line}");
            text
        };
        let fails = |line: &str| match run_line(&engine, line).0 {
            State::Failed(e) => e,
            other => panic!("{line}: {other:?}"),
        };
        assert_eq!(run("config glass 0.2").lines().next(), Some("glass is 0.2 now, instead of 0.14. “undo” takes it back."));
        assert_eq!(engine.config().glass, 0.2);
        assert_eq!(run("config glass=0.2"), "glass is 0.2, as it was.");
        assert_eq!(run("config set glass = .3 ").lines().next(), Some("glass is 0.3 now, instead of 0.2. “undo” takes it back."));
        let about = run("config get glass");
        assert!(
            about.starts_with("glass is 0.3\nGlass. ")
                && about.contains("a number from 0 to 1.")
                && about.contains("without that it is 0.14")
        );
        assert!(run("config").contains("glass\t0.3\tchanged here"));
        assert_eq!(run("undo"), "glass is 0.2 again.");
        assert_eq!(run("undo"), "glass is 0.14 again.");
        assert!(fails("undo").starts_with("No setting"));
        // Switching something on says what it means.
        assert!(run("config clipboard on").contains("Some password managers"));
        assert_eq!(run("config reset clipboard").lines().next(), Some("clipboard is off again."));
        assert_eq!(run("config clipboard yes && config clipboard = off").lines().count(), 3);
        assert_eq!(run("config reset clipboard"), "clipboard isn't changed here. It is off.");

        // Lists.
        run("config files.folders ~/Documents \"/data/my files\"");
        assert_eq!(engine.config().files.folders.as_ref().map(Vec::len), Some(2));
        run("config files.folders + ~/Music ~/Documents");
        run("config files.folders - \"/data/my files\"");
        assert_eq!(engine.config().files.folders, Some(vec!["~/Documents".into(), "~/Music".into()]));
        assert!(run("config commands_off timer nothing").contains("no command with this name now: nothing"));
        assert!(fails("timer 5m").contains("switched off. This switches it on again: config commands_off - timer"));
        assert!(run("help").contains("Switched off: timer, nothing.") && run("help timer").contains("is switched off"));
        assert_eq!(
            run("config commands_off - timer nothing").lines().next(),
            Some("commands_off is none now, instead of timer, nothing. “undo” takes it back.")
        );
        assert!(run("config searches.gh https://a.example/?q=%s").contains("gh"));
        assert_eq!(engine.config().searches["gh"], "https://a.example/?q=%s");
        assert!(run("config web_search kagi").starts_with("web_search is kagi now, instead of duckduckgo."));
        let changed = run("config reset all");
        assert!(
            ["files.folders", "searches.gh", "web_search"].iter().all(|n| changed.contains(n)) && !changed.contains("glass"),
            "{changed}"
        );
        assert_eq!(*engine.config(), commands.0.settings.read(&engine.around()).config);
        assert!(run("config reset all").starts_with("Nothing is changed here"));
        assert_eq!(run("undo").lines().count(), changed.lines().count() - 1, "all of them are one step");

        // Each setting of the window has one step back, and this is a change for all of them.
        let ours = [
            ("apps", "used"),
            ("lines", "log"),
            ("lines_off", "cricket rain"),
            ("log", "last"),
            ("keys", "off"),
            ("hints", "on"),
            ("width", "1000"),
            ("place", "top"),
            ("hide", "web windows"),
            ("order", "plugins apps"),
        ];
        assert_eq!(ours.len(), keys::all().filter(|k| k.name.starts_with("window.")).count());
        let first = engine.config();
        for (name, value) in ours {
            let before = engine.config();
            assert!(run(&format!("config window.{name} {value}")).contains("“undo” takes it back"), "{name}");
            assert_ne!(engine.config().window, before.window, "{name}");
            run("undo");
            assert_eq!(engine.config().window, before.window, "{name}");
            run(&format!("config window.{name} {value}"));
        }
        assert_eq!(engine.config().window.order, ["plugins", "apps"]);
        // As the launcher shows a list it can be typed as well. In a path a comma may be a part of the name.
        for typed in ["commands, apps", "commands,apps", "commands , apps,", "none + commands, apps", "windows, commands, apps - windows,"]
        {
            let (first, sign) = typed.split_once(" + ").or(typed.split_once(" - ")).unwrap_or((typed, ""));
            run(&format!("config window.order {first}"));
            if !sign.is_empty() {
                run(&format!("config window.order {} {sign}", if typed.contains('+') { '+' } else { '-' }));
            }
            assert_eq!(engine.config().window.order, ["commands", "apps"], "{typed}");
        }
        assert!(fails("config window.order ,").contains("a list of these"));
        run("config window.order plugins apps");
        // They are still there after a restart.
        let again = Commands::new(Settings::new(vec![dir.0.join("config")], dir.0.join("state")));
        assert_eq!(again.config().window, engine.config().window);
        ours.iter().for_each(|(name, _)| drop(run(&format!("config reset window.{name}"))));
        assert_eq!(engine.config().window, first.window);

        // The address of a calendar may have a key in it.
        let line = "config calendar.sources https://a.example/top-secret.ics";
        let said = fails(line);
        assert!(
            said.contains("“agenda add <address>”") && !said.contains("top-secret") && engine.config().calendar.sources.is_empty(),
            "{said}"
        );
        for line in [
            line, "config calendar.source https://a.example/top-secret.ics", "config set calendar.sources x",
            "alias c = config calendar.sources https://b",
        ] {
            assert!(commands.private(line), "{line}");
        }
        for line in [
            "config web_search https://a.example/%s", "config searches.a https://a.example/%s", "config glass 1", "config",
            "alias a = web x",
        ] {
            assert!(!commands.private(line), "{line}");
        }
        assert!(!run("config").contains("top-secret") && !run("config calendar.sources").contains("top-secret"));
        assert!(!fails("config calendar.sources - https://a.example/other-secret").contains("other-secret"));
        assert!(!fails("config calendar.sources http://a.example/other-secret").contains("other-secret"));
        assert!(engine.history(99).iter().all(|l| !l.contains("secret")), "{:?}", engine.history(99));

        for (line, part) in [
            ("config idle 5", "Did you mean “wallpaper.idle”?"),
            ("config glass 5", "from 0 to 1"),
            ("config wallpaper.battery fast", "\"still\", \"slow\" or \"full\""),
            ("config commands_off help", "without help"),
            ("config files.folders - ~/nowhere", "isn't in"),
            ("config searches.new", "This makes one"),
            ("config searches.a=b x", "must be an address"),
            ("config aliases", "a command of their own"),
            ("config reset", "Changed here: "),
            ("config reset nothing", "no setting “nothing”"),
        ] {
            let e = fails(line);
            assert!(e.contains(part), "{line}: {e}");
        }

        // The file has the last word, also after it says again what it said before.
        run("config results 7");
        write(&dir, "results = 9");
        until("the file", || engine.config().results == 9);
        write(&dir, "");
        until("nothing in the file", || engine.config().results == Config::default().results);
        run("config results 7");
        assert!(run("config results").contains("Changed here; without that"));
    }

    #[test]
    fn only_the_user_changes_settings() {
        let (_dir, engine, _events, _) = start();
        run(&engine, "config glass 0.2");
        for line in [
            "config glass 0.3", "config reset glass", "config reset all", "undo", "font size 1.2", "font reset", "settings",
            "config glass =",
        ] {
            let out = engine.launch(line, crate::Source::Timer, Default::default()).unwrap();
            let e = out.0.wait(Duration::from_secs(5)).unwrap();
            assert!(matches!(&e.state, State::Failed(e) if e.contains("not a plugin")), "{line}: {:?}", e.state);
        }
        assert_eq!(engine.config().glass, 0.2);
    }

    #[test]
    fn settings_are_completed() {
        let (_dir, _engine, _events, commands) = start();
        let find = |text: &str| {
            let mut all = commands.search(&Query::new(text));
            all.sort_by_key(|i| -i.score);
            all
        };
        let titles = |text: &str| find(text).into_iter().map(|i| i.title).collect::<Vec<_>>();
        assert_eq!(titles("config gla"), ["config glass", "config gla"]);
        assert_eq!(titles("config idle"), ["config wallpaper.idle", "config idle"]);
        assert_eq!(
            titles("config wallpaper.battery "),
            ["config wallpaper.battery", "config wallpaper.battery slow", "config wallpaper.battery full"]
        );
        assert_eq!(titles("config wallpaper.battery f"), ["config wallpaper.battery full", "config wallpaper.battery f"]);
        assert_eq!(titles("config clipboard ")[1..], ["config clipboard on"]);
        assert!(titles("config ").len() > 5 && titles("config glass 0.2") == ["config glass 0.2"]);
        // Nothing sensitive because of a line that isn't finished.
        let on = find("config clipboard o").into_iter().find(|i| i.title == "config clipboard on").unwrap();
        assert_eq!((on.choice, on.action), (Choice::ByHand, Action::Run("config clipboard on".into())));
        assert!(titles("help rain").contains(&"weather [city]".to_string()));
        assert!(find("help rain")[1..].iter().all(|i| i.choice == Choice::ByHand));
    }

    #[test]
    fn fonts() {
        let (_dir, engine, events, _) = start();
        std::thread::spawn(move || {
            while let Ok(event) = events.recv_blocking() {
                if let Event::Fonts(answer) = event {
                    let all = ["Inter", "Fira Code", "inter", "Fira Code", "Sans Forgetica", ".hidden", "bad\u{1b}[2J", "", "A & B"];
                    let _ = answer.try_send(all.map(String::from).into());
                }
            }
        });
        let run = |line: &str| run(&engine, line);
        let all = run("font").1;
        assert!(all.contains("prompt and the log: the launcher's own") && all.contains("A & B\n") && all.contains("Fira Code"), "{all}");
        assert!(!all.contains("hidden") && !all.contains("bad") && all.to_lowercase().matches("inter\n").count() == 1, "{all}");
        run("font fira code");
        run("font sans \"Inter\"");
        run("font size 1.2");
        let font = |engine: &Arc<Engine>| engine.config().font.clone();
        let f = font(&engine);
        assert_eq!((f.mono.as_str(), f.sans.to_lowercase().as_str(), f.size), ("Fira Code", "inter", 1.2));
        run("font \"a & b\"");
        assert_eq!(font(&engine).mono, "A & B");
        run("font Sans Forgetica");
        assert_eq!(font(&engine).mono, "Sans Forgetica");
        assert!(run("font code").1.contains("With “code” in the name:\nFira Code"));
        assert!(run("font sans").1.to_lowercase().contains("names and texts: inter"));
        assert!(
            matches!(run("font Intre").0, State::Failed(e) if e.contains("Did you mean “Inter”") || e.contains("Did you mean “inter”"))
        );
        assert!(matches!(run("font size 9").0, State::Failed(e) if e.contains("from 0.8 to 1.5")));
        run("font reset");
        assert_eq!(font(&engine), Config::default().font);
    }

    #[test]
    fn says_it_again() {
        let (_dir, engine, _events, _) = start();
        for (line, said) in [("echo a \"b | c\"", "a b | c"), ("echo x | echo", "x"), ("echo x | echo y", "y")] {
            assert_eq!(run(&engine, line).1, said, "{line}");
        }
    }

    #[test]
    fn the_page() {
        use crate::page::{Body, Field, Input, Page, PageEvent, Row};
        let (dir, engine, events, commands) = start();
        // What the window has: the newest page, and then nothing more on the way.
        let newest = |fits: &dyn Fn(&Page) -> bool| {
            let start = Instant::now();
            loop {
                match events.try_recv() {
                    Ok(Event::Page(p)) if fits(&p) => return p,
                    Ok(_) => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(2)),
                }
                assert!(start.elapsed() < Duration::from_secs(10), "no such page");
            }
        };
        let any = |_: &Page| true;
        let field = |p: &Page, name: &str| -> Option<Field> {
            let fields = p.cards.iter().filter_map(|c| if let Body::Form { fields, .. } = &c.body { Some(fields) } else { None }).flatten();
            fields.into_iter().find(|f| f.id.starts_with(&format!("{name}#"))).cloned()
        };
        let rows = |p: &Page, card: &str| -> Vec<Row> {
            match p.cards.iter().find(|c| c.id == card).map(|c| &c.body) {
                Some(Body::List { rows, .. }) => rows.clone(),
                _ => vec![],
            }
        };
        let submit = |p: &Page, card: &str, values: &[(&str, &str)]| {
            let values = values.iter().map(|(name, v)| (field(p, name).unwrap().id, Value::from(*v))).collect();
            engine.page_event(p, PageEvent::Submit { card: card.into(), values });
        };
        let press = |p: &Page, card: &str, row: &str| {
            engine.page_event(p, PageEvent::Row { card: card.into(), row: row.into(), button: Some("x".into()) });
        };

        run(&engine, "settings");
        let p = newest(&any);
        assert_eq!((p.provider.as_str(), p.title.as_str(), p.tab, p.tabs.len()), ("core", "Settings", 0, 10));
        // Every setting has a place, and no value of its own there is wrong.
        let mut seen = std::collections::BTreeSet::new();
        for tab in 0..p.tabs.len() {
            engine.page_event(&p, PageEvent::Tab(tab));
            let p = newest(&|p| p.tab == tab);
            seen.extend(keys::all().filter(|k| field(&p, k.name).is_some()).map(|k| k.name));
            assert!(p.cards.len() > 1, "{tab}");
            if tab == 1 {
                assert_eq!(rows(&p, "results").len(), 5);
                assert!(p.cards.iter().any(|c| c.id == "lines"));
                seen.extend(["window.hide", "window.order", "window.lines_off"]);
            }
        }
        seen.insert("commands_off");
        assert_eq!(seen.len(), keys::all().count());

        // At once: a slider, whose last value counts.
        run(&engine, "settings look");
        let p = newest(&|p| p.tab == 0);
        for step in 0..=50 {
            let value = serde_json::json!(step as f64 / 100.);
            engine.page_event(&p, PageEvent::Change { card: "now".into(), field: field(&p, "glass").unwrap().id, value });
        }
        let p = newest(&|p| matches!(field(p, "glass").unwrap().input, Input::Slider { value, .. } if value == 0.5));
        assert_eq!(engine.config().glass, 0.5);
        assert_eq!((rows(&p, "changed")[0].title.as_str(), rows(&p, "changed")[0].note.as_str()), ("Glass", "0.5"));
        press(&p, "changed", "glass");
        newest(&|p| rows(p, "changed").is_empty());
        assert_eq!(engine.config().glass, 0.14);
        run(&engine, "undo");
        assert_eq!(engine.config().glass, 0.5);
        run(&engine, "undo");
        assert_eq!(engine.config().glass, 0.14, "a slider is one step");

        run(&engine, "settings changed");
        let p = newest(&|p| p.cards.iter().any(|c| c.id == "none"));
        assert!(matches!(&p.cards.last().unwrap().body, Body::Text(lines) if lines[0].0[0].text == "Nothing is changed here."));
        run(&engine, "config results 7");
        run(&engine, "settings changed");
        let only = newest(&|p| field(p, "results").is_some());
        assert_eq!((rows(&only, "changed").len(), field(&only, "wallpaper.idle"), field(&only, "terminal")), (1, None, None));
        run(&engine, "settings look");
        let p = newest(&|p| p.tab == 0 && field(p, "font.mono").is_some());

        // Texts have a button. What doesn't fit stays there, with the reason.
        submit(&p, "texts", &[("font.mono", " Fira Code "), ("font.sans", "")]);
        newest(&|p| matches!(&field(p, "font.mono").unwrap().input, Input::Text { value, .. } if value == "Fira Code"));
        run(&engine, "settings terminal");
        let p = newest(&|p| field(p, "terminal").is_some());
        assert!(matches!(&field(&p, "find").unwrap().input, Input::Text { value, .. } if value == "terminal"));
        submit(&p, "texts", &[("terminal", "foot \"-e")]);
        let p = newest(&|p| !field(p, "terminal").unwrap().warn.is_empty());
        submit(&p, "texts", &[("terminal", "foot -e \"a b\"")]);
        let p = newest(&|p| field(p, "terminal").unwrap().warn.is_empty());
        assert_eq!(engine.config().terminal, ["foot", "-e", "a b"]);
        assert!(matches!(&field(&p, "terminal").unwrap().input, Input::Text { value, .. } if value == "foot -e \"a b\""));

        // Lists, without showing the key in an address.
        engine.page_event(&p, PageEvent::Tab(4));
        let p = newest(&|p| p.tab == 4 && field(p, "calendar.sources").is_some());
        let first = field(&p, "calendar.sources").unwrap().id;
        submit(&p, "add:calendar.sources", &[("calendar.sources", "http://a.example/x")]);
        let p = newest(&|p| !field(p, "calendar.sources").unwrap().warn.is_empty());
        assert_eq!(field(&p, "calendar.sources").unwrap().id, first, "what was typed is still there");
        submit(&p, "add:calendar.sources", &[("calendar.sources", "https://a.example/key.ics")]);
        let p = newest(&|p| field(p, "calendar.sources").unwrap().warn.contains("agenda add"));
        assert!(engine.config().calendar.sources.is_empty(), "a key would be in a file");
        submit(&p, "add:calendar.sources", &[("calendar.sources", "~/key.ics")]);
        let p = newest(&|p| !rows(p, "list:calendar.sources").is_empty() && field(p, "calendar.sources").unwrap().id != first);
        assert_eq!(rows(&p, "list:calendar.sources")[0].title, "~/key.ics");
        press(&p, "list:calendar.sources", "~/key.ics");
        newest(&|p| rows(p, "list:calendar.sources").is_empty());
        assert!(engine.config().calendar.sources.is_empty());

        // What comes up while somebody types: switches, and places.
        run(&engine, "settings window");
        let p = newest(&|p| p.tab == 1);
        let said = |p: &Page| -> String {
            let one = |r: &Row| {
                let buttons: String = r.buttons.iter().map(|b| &b.id[..1]).collect();
                format!("{}{}:{buttons}", if r.on == Some(true) { "" } else { "!" }, r.id)
            };
            rows(p, "results").iter().map(one).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(said(&p), "apps:f windows:f commands:f plugins:f web:");
        let button = |row: &str, button: &str| {
            engine.page_event(&p, PageEvent::Row { card: "results".into(), row: row.into(), button: Some(button.into()) });
        };
        let check = |row: &str, on| engine.page_event(&p, PageEvent::Check { card: "results".into(), row: row.into(), on });
        check("web", false);
        check("commands", false);
        newest(&|p| said(p) == "apps:f windows:f !commands:f plugins:f !web:");
        check("web", true);
        button("windows", "first");
        button("plugins", "first");
        newest(&|p| said(p) == "plugins:n windows:un apps:f !commands:f web:");
        button("windows", "up");
        button("windows", "up"); // Further up than the first there is nothing.
        let p2 = newest(&|p| said(p) == "windows:n plugins:un apps:f !commands:f web:");
        let changed: Vec<_> = rows(&p2, "changed").into_iter().map(|r| (r.note, r.subtitle)).collect();
        assert_eq!(changed[1], (String::new(), "windows, plugins · Otherwise none".into()), "the title needs the room");
        assert_eq!(rows(&p2, "changed").iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["window.hide", "window.order"]);
        button("plugins", "none");
        button("web", "first"); // The window has no such button, and nothing comes of it.
        let p2 = newest(&|p| p.cards.iter().any(|c| c.id == "said"));
        assert_eq!(said(&p2), "windows:n apps:f !commands:f plugins:f web:");
        let window = engine.config().window.clone();
        assert_eq!((window.hide, window.order), (vec!["commands".to_string()], vec!["windows".to_string()]));
        press(&p2, "changed", "window.order");
        press(&p2, "changed", "window.hide");
        newest(&|p| said(p) == "apps:f windows:f commands:f plugins:f web:" && rows(p, "changed").is_empty());
        // Whoever looks for one of the two finds the list for both, and with it the way back for both.
        for (changed, other) in [("window.hide", "window.order"), ("window.order", "window.hide")] {
            run(&engine, &format!("config {changed} windows"));
            run(&engine, &format!("settings {other}"));
            let p = newest(&|p| matches!(&field(p, "find").unwrap().input, Input::Text { value, .. } if value == other));
            assert_eq!(rows(&p, "results").len(), 5);
            assert_eq!(rows(&p, "changed").iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), [changed], "looking for {other}");
            press(&p, "changed", changed);
            newest(&|p| rows(p, "changed").is_empty());
            assert!(engine.config().window.hide.is_empty() && engine.config().window.order.is_empty());
        }
        run(&engine, "settings come first");
        newest(&|p| rows(p, "results").len() == 5 && p.cards.iter().all(|c| c.id != "lines"));

        // A switch for each plugin that has a line, and for those that were taken out.
        let line =
            |name: &str| Some((Line(vec![crate::Span { text: format!("{name}: "), ..Default::default() }, Default::default()]), None));
        engine.status(crate::PLUGINS, "rain", line("Rain"));
        engine.status(crate::PLUGINS, "z", line("Cricket"));
        run(&engine, "config window.lines_off old, rain");
        run(&engine, "settings window");
        let switches =
            |p: &Page| rows(p, "lines").iter().map(|r| format!("{} {} {:?}", r.id, r.title, r.on.unwrap())).collect::<Vec<_>>().join(", ");
        let p = newest(&|p| switches(p) == "z Cricket true, rain Rain false, old old false");
        for (row, on) in [("rain", true), ("old", true), ("z", false)] {
            engine.page_event(&p, PageEvent::Check { card: "lines".into(), row: row.into(), on });
        }
        newest(&|p| switches(p) == "z Cricket false, rain Rain true");
        assert_eq!(engine.config().window.lines_off, ["z"]);
        run(&engine, "config reset window.lines_off");

        // Searches, commands and aliases.
        run(&engine, "settings search");
        let p = newest(&|p| p.tab == 2);
        submit(&p, "new search", &[("search", "gh"), ("address", "https://a.example/?q=%s")]);
        let p = newest(&|p| rows(p, "searches").iter().any(|r| r.id == "gh"));
        assert_eq!(rows(&p, "changed searches").len(), 1);
        run(&engine, "settings changed");
        newest(&|p| rows(p, "changed searches").len() == 1 && rows(p, "searches").is_empty());
        run(&engine, "settings search");
        let p = newest(&|p| p.tab == 2 && rows(p, "searches").len() == 4);
        press(&p, "searches", "yt");
        press(&p, "searches", "gh");
        newest(&|p| rows(p, "searches").len() == 2);
        assert!(!engine.config().searches.contains_key("yt"));
        run(&engine, "settings commands");
        let p = newest(&|p| p.tab == 8);
        assert!(rows(&p, "commands").iter().all(|r| r.id != "help" && r.on == Some(true)));
        engine.page_event(&p, PageEvent::Check { card: "commands".into(), row: "timer".into(), on: false });
        let p = newest(&|p| rows(p, "commands").iter().any(|r| r.id == "timer" && r.on == Some(false)));
        engine.page_event(&p, PageEvent::Check { card: "commands".into(), row: "timer".into(), on: true });
        newest(&|p| rows(p, "commands").iter().all(|r| r.on == Some(true)));
        run(&engine, "settings aliases");
        let p = newest(&|p| p.tab == 9);
        assert!(rows(&p, "aliases").iter().all(|r| r.buttons.is_empty()), "those are from the file");
        submit(&p, "new alias", &[("alias", "a b"), ("line", "help")]);
        newest(&|p| field(p, "line").unwrap().warn.contains("can't be the name"));
        submit(&p, "new alias", &[("alias", "h"), ("line", "help")]);
        let p = newest(&|p| rows(p, "aliases").iter().any(|r| r.id == "h" && !r.buttons.is_empty()));
        press(&p, "aliases", "h");
        newest(&|p| rows(p, "aliases").iter().all(|r| r.id != "h"));

        // A switch that is refused goes back, and what the file says is on the page at once.
        write(&dir, "clipboard = fasle");
        run(&engine, "settings private");
        let p = newest(&|p| p.tab == 6 && field(p, "clipboard").unwrap().help.contains("mistake"));
        let switch = field(&p, "clipboard").unwrap().id;
        engine.page_event(&p, PageEvent::Change { card: "now".into(), field: switch.clone(), value: true.into() });
        let p = newest(&|p| field(p, "clipboard").unwrap().warn.contains("stays off"));
        assert!(field(&p, "clipboard").unwrap().id != switch && !engine.config().clipboard);
        write(&dir, "clipboard = true");
        let p = newest(&|p| matches!(field(p, "clipboard").unwrap().input, Input::Switch(true)));
        assert!(field(&p, "clipboard").unwrap().help.ends_with(" · From config.toml"));

        // Looking for something, also something that isn't there. And closed is closed.
        engine.page_event(&p, PageEvent::Change { card: "find".into(), field: field(&p, "find").unwrap().id, value: "zebra".into() });
        newest(&|p| p.cards.iter().any(|c| c.id == "none"));
        engine.page_event(&p, PageEvent::Closed);
        until("closed", || !commands.0.page.is_open());
        while events.try_recv().is_ok() {}
        run(&engine, "config glass 0.4");
        assert!(!std::iter::from_fn(|| events.try_recv().ok()).any(|e| matches!(e, Event::Page(_))));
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
        let troubles = || {
            let all = std::iter::from_fn(|| events.try_recv().ok());
            let all = all.filter_map(|e| if let Event::Status(all) = e { Some(all) } else { None });
            all.map(|all| all.iter().map(|s| format!("{} {}", s.id, s.line.text())).collect::<Vec<_>>().join(", ")).collect::<Vec<_>>()
        };
        let said = engine.reload().unwrap_err();
        assert!(said.contains("line 2") && said.ends_with("Everything else applies."), "{said}");
        let notices = |e: &Engine| e.log(None, 99).iter().filter(|e| e.text().contains("“results”")).count();
        engine.reload().unwrap_err();
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(notices(&engine), 1);
        let mistake = "settings There is a mistake in the settings. “config” shows it";
        assert_eq!(troubles(), [mistake], "once, and as long as it is there");
        fs::write(real.join("a.toml"), "theme = 'dusk'\nresults = 'y'").unwrap();
        engine.reload().unwrap_err();
        assert_eq!(troubles(), ["", mistake], "another one is news, although it has the same words");
        fs::write(real.join("a.toml"), "theme = 'dusk'\nresults = 'x'").unwrap();
        engine.reload().unwrap_err();
        troubles();
        let messages = |e: &Engine| e.log(None, 99).iter().filter(|e| e.input == SETTINGS).map(Entry::text).collect::<Vec<_>>();
        assert_eq!(messages(&engine).len(), 1, "it takes the place of the first one");
        // Another run with the same log.
        let again = Commands::new(Settings::new(vec![dir.0.join("config")], dir.0.join("state")));
        again.0.apply(&engine, false);
        assert_eq!((notices(&engine), messages(&engine).len()), (1, 1));
        troubles();
        fs::write(real.join("a.toml"), "theme = 'dusk'").unwrap();
        let after = Commands::new(Settings::new(vec![dir.0.join("config")], dir.0.join("state")));
        after.0.apply(&engine, false);
        assert_eq!(messages(&engine), [""; 0]);
        assert_eq!(troubles(), [""]);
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
