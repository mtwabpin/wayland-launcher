use super::*;
use crate::engine::{Engine, Event};
use crate::store::Memory;
use crate::{Action, CommandInfo, Icon, Provider, Query};
use std::sync::Mutex;

/// Finds what it is told to find, and writes down what it was asked.
struct Finds {
    id: &'static str,
    finds: &'static [&'static str],
    commands: &'static [&'static str],
    items: Vec<Item>,
    asked: Mutex<Vec<String>>,
}

impl Provider for Finds {
    fn id(&self) -> &str {
        self.id
    }
    fn finds(&self) -> &'static [&'static str] {
        self.finds
    }
    fn commands(&self) -> Vec<CommandInfo> {
        self.commands.iter().map(|n| CommandInfo { name: n.to_string(), usage: "<x>".into(), about: String::new() }).collect()
    }
    fn search(&self, query: &Query) -> Vec<Item> {
        self.asked.lock().unwrap().push(query.text.clone());
        self.items.clone()
    }
}

fn item(id: &str, kind: Kind, score: i32) -> Item {
    Item {
        id: id.into(),
        title: id.into(),
        subtitle: String::new(),
        icon: Icon::None,
        kind,
        matched: vec![],
        score,
        action: Action::Run(id.into()),
        more: vec![],
        choice: if kind == Kind::Web { Choice::ByHand } else { Choice::Free },
        provider: String::new(),
    }
}

fn all_of(kinds: &[&str]) -> Vec<String> {
    kinds.iter().map(|k| k.to_string()).collect()
}

/// A launcher that finds results of all kinds, whatever is typed.
struct World {
    all: Vec<Arc<Finds>>,
    engine: Arc<Engine>,
    events: async_channel::Receiver<Event>,
}

impl World {
    fn new(change: impl FnOnce(&mut Config)) -> World {
        use Kind::*;
        let help = Item { choice: Choice::ByHand, ..item("command:help", Command, 90) };
        let core = vec![item("command:theme", Command, 790), item("command:rain", Command, 790), help, item("alias:t", Command, 780)];
        let apps = vec![item("named", App, 1600), item("app", App, 830), item("app 2", App, 310), item("web", Web, -i32::MAX)];
        World::of(
            vec![
                ("core", &[], &["theme", "help"], core),
                ("apps", &["apps", "web"], &["open"], apps),
                ("windows", &["windows"], &["focus"], vec![item("window", Window, 780)]),
                ("files", &[], &["find"], vec![item("file", File, 600), item("note", Command, 590)]),
                ("tools", &[], &["copy"], vec![item("sum", Answer, 2000), item("date", Event, 500)]),
                (crate::PLUGINS, &["plugins"], &["rain"], vec![item("plugin", Plugin, 500)]),
            ],
            change,
        )
    }

    #[allow(clippy::type_complexity)]
    fn of(
        all: Vec<(&'static str, &'static [&'static str], &'static [&'static str], Vec<Item>)>,
        change: impl FnOnce(&mut Config),
    ) -> World {
        let one = |(id, finds, commands, items)| Arc::new(Finds { id, finds, commands, items, asked: Mutex::default() });
        let all: Vec<Arc<Finds>> = all.into_iter().map(one).collect();
        let mut config = Config::default();
        change(&mut config);
        let providers = all.iter().map(|p| p.clone() as Arc<dyn Provider>).collect();
        let (engine, events) = Engine::new(config, Arc::new(Memory::default()), providers);
        World { all, engine, events }
    }

    fn set(&self, change: impl FnOnce(&mut Config)) {
        let mut config = Config::clone(&self.engine.config());
        change(&mut config);
        self.engine.set_config(config);
    }

    /// The next whole list for this search, on one line.
    fn next(&self, number: u64) -> String {
        loop {
            if let Event::Results { search, items, whole: true } = self.events.recv_blocking().unwrap()
                && search == number
            {
                return items.into_iter().map(|i| i.id).collect::<Vec<_>>().join(", ");
            }
        }
    }

    fn found(&self, text: &str) -> String {
        self.all.iter().for_each(|p| p.asked.lock().unwrap().clear());
        self.next(self.engine.search(text))
    }

    /// Who was asked since then.
    fn asked(&self) -> String {
        self.all.iter().filter(|p| !p.asked.lock().unwrap().is_empty()).map(|p| p.id).collect::<Vec<_>>().join(" ")
    }
}

const ALL: &str = "sum, named, app, command:theme, command:rain, alias:t, window, file, note, date, plugin, app 2, command:help, web";

#[test]
fn as_before_without_settings() {
    let w = World::new(|_| {});
    assert_eq!((w.found("x").as_str(), w.asked().as_str()), (ALL, "core apps windows files tools plugins"));
}

#[test]
fn hidden_ones_are_not_even_asked() {
    let w = World::new(|c| c.window.hide = all_of(&["windows", "plugins"]));
    assert_eq!(w.found("x"), "sum, named, app, command:theme, alias:t, file, note, date, app 2, command:help, web");
    assert_eq!(w.asked(), "core apps files tools");
    // Half of what the apps find is wanted.
    w.set(|c| c.window.hide = all_of(&["web", "windows"]));
    assert_eq!(w.found("x"), ALL.replace(", web", "").replace(" window,", ""));
    assert_eq!(w.asked(), "core apps files tools plugins");
    w.set(|c| c.window.hide = all_of(&RESULTS));
    assert_eq!((w.found("x").as_str(), w.asked().as_str()), ("sum, file, date", "core files tools"));
    // Below the empty prompt is what another setting says.
    assert_eq!(w.found(" "), ALL);
}

/// Enter runs it, so it is there to see.
#[test]
fn a_command_that_was_typed_in_full() {
    let two = vec![item("command:theme", Kind::Command, 1500), item("command:themes", Kind::Command, 790)];
    let w = World::of(vec![("core", &[], &["theme", "themes"], two)], |c| c.window.hide = all_of(&RESULTS));
    assert_eq!(w.found("theme"), "command:theme");

    // With something behind it, also what it finds: only who wants windows types “focus”.
    let w = World::new(|c| c.window.hide = all_of(&RESULTS));
    for (text, found, asked) in [
        ("focus", "sum, file, date", "core files tools"),
        ("focus x", "sum, window, file, date", "core windows files tools"),
        (" focus x", "sum, window, file, date", "core windows files tools"),
        ("find x", "sum, file, note, date", "core files tools"),
        ("theme x", "sum, command:theme, command:rain, alias:t, file, date, command:help", "core files tools"),
        ("open x", "sum, file, date", "core files tools"),
        ("rain x", "sum, file, date", "core files tools"),
    ] {
        assert_eq!((w.found(text).as_str(), w.asked().as_str()), (found, asked), "{text}");
    }
    w.set(|c| drop(c.aliases.insert("focus".into(), "help".into())));
    assert_eq!((w.found("focus x").as_str(), w.asked().as_str()), ("sum, file, date", "core files tools"), "it is something else now");
}

#[test]
#[rustfmt::skip]
fn whole_kinds_come_first() {
    let first = |kinds: &[&str]| World::new(|c| c.window.order = all_of(kinds)).found("x");
    // What was typed in full stays on top, and the web at the end.
    assert_eq!(first(&["windows"]), "sum, named, window, app, command:theme, command:rain, alias:t, file, note, date, plugin, app 2, command:help, web");
    // The command of a plugin comes with the plugins. Help, which has the word only in its description, isn't raised.
    assert_eq!(first(&["windows", "commands", "plugins"]),
        "sum, named, window, command:theme, alias:t, note, command:rain, plugin, app, file, date, app 2, command:help, web");
    assert_eq!(first(&["apps"]), "sum, named, app, app 2, command:theme, command:rain, alias:t, window, file, note, date, plugin, command:help, web");
    let w = World::new(|c| (c.window.order, c.window.hide) = (all_of(&["plugins", "apps"]), all_of(&["apps", "commands"])));
    assert_eq!(w.found("x"), "sum, command:rain, plugin, window, file, date, web");
}

/// The prompt may have a text in it while a setting changes, on a page or in a terminal.
#[test]
fn a_change_counts_at_once() {
    let w = World::new(|_| {});
    let number = w.engine.search("x");
    assert_eq!(w.next(number), ALL);
    w.set(|c| c.window.hide = all_of(&RESULTS));
    assert_eq!(w.next(number), "sum, file, date");
    w.set(|c| c.window.hide.clear());
    assert_eq!(w.next(number), ALL);
    // Nobody is asked again for another setting.
    w.all.iter().for_each(|p| p.asked.lock().unwrap().clear());
    w.set(|c| c.window.keys = false);
    assert_eq!(w.asked(), "");
}
