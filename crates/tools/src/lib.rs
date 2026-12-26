//! Tools: calculator, units, dates, timers, and shell commands with "$".
use launcher_core::saved::undo::Keep;
use launcher_core::{Action, Call, CommandInfo, Due, Found, Icon, Item, Kind, Output, Provider, Query};
use serde_json::Value;
use shell::Shell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use timers::Timers;

mod ansi;
mod calc;
mod dates;
mod number;
mod shell;
mod timers;
mod units;
mod zones;

pub use dates::day;

pub struct Tools {
    timers: Arc<Timers>,
    shell: Arc<Shell>,
}

impl Default for Tools {
    fn default() -> Tools {
        Tools::new(launcher_core::paths::state().join("timers.json"), Shell::default())
    }
}

impl Tools {
    fn new(timers: PathBuf, shell: Shell) -> Tools {
        Tools { timers: Timers::new(timers), shell: Arc::new(shell) }
    }
}

/// A question that a line asks, answered.
struct Answer {
    shown: String,
    copied: String,
    /// What kind of answer it is, in small type below it.
    about: String,
    /// The small type also belongs into the log: a day, a place.
    explain: bool,
    /// Other things to copy: what to call it, and the text.
    more: Vec<(String, String)>,
}

/// `typing` also answers what isn't quite finished. An error is a question without an answer, such as 1 / 0.
fn answer(line: &str, typing: bool) -> Option<Result<Answer, String>> {
    if let Some(sum) = calc::sum(line, typing) {
        return Some(sum.map(sum_answer));
    }
    if let Some(converted) = units::convert(line) {
        return Some(converted.map(unit_answer));
    }
    let now = jiff::ZonedDateTime::now();
    zones::answer(line, &now).or_else(|| dates::answer(line, &now, false)).map(Ok)
}

/// The commands that answer a question. Here a single word or number is enough: "calc pi", "date tomorrow".
fn asked(command: &str, text: &str) -> Option<Result<Answer, String>> {
    let text = text.trim();
    let now = jiff::ZonedDateTime::now();
    let found = match (command, text) {
        ("calc" | "convert", "") => None,
        ("date", "") => dates::answer("today", &now, true),
        ("time", "") => Some(zones::here(&now)),
        ("calc", _) => match calc::sum(text, false) {
            Some(sum) => return Some(sum.map(sum_answer)),
            None => calc::value(text).map(|value| sum_answer(calc::Sum { value, base: 10 })),
        },
        ("convert", _) => {
            return units::convert(text).map(|c| c.map(unit_answer)).or(Some(Err("Write it like this: convert 5 mi to km".into())));
        }
        ("date", _) => dates::answer(text, &now, true),
        // "time until 18:00" is about a date.
        ("time", _) => zones::asked(text, &now)
            .or_else(|| dates::answer(&format!("time {text}"), &now, true))
            .or_else(|| dates::answer(text, &now, true)),
        _ => return None,
    };
    Some(found.ok_or_else(|| match command {
        "calc" => "Write a sum, for example: calc 18 * 1.21".into(),
        "date" => format!("“{text}” isn't a date. Try: date today + 3 weeks"),
        _ => format!("No city, country or time zone called “{text}”. Try a larger city nearby"),
    }))
}

fn sum_answer(sum: calc::Sum) -> Answer {
    let (shown, copied) = sum.text();
    Answer { shown, copied, about: if sum.rounded() { "Sum, rounded" } else { "Sum" }.into(), explain: false, more: vec![] }
}

fn unit_answer(c: units::Converted) -> Answer {
    Answer {
        shown: c.shown(),
        copied: c.with(&c.number),
        more: vec![(format!("Copy {}", c.number), c.number)],
        about: c.about,
        explain: false,
    }
}

/// The commands about something that waits for its time.
fn timed(command: &str) -> bool {
    matches!(command, "timer" | "remind" | "reminders" | "alarm" | "stopwatch")
}

fn shell_command(line: &str) -> Option<&str> {
    line.trim_start().strip_prefix('$').map(str::trim)
}

impl Provider for Tools {
    fn id(&self) -> &str {
        "tools"
    }

    fn start(&self, engine: std::sync::Weak<launcher_core::Engine>) {
        if let Some(engine) = engine.upgrade() {
            let shell = self.shell.clone();
            engine.at_end(move || shell.end());
        }
        self.timers.start(engine);
        // Reading the list of time zones takes a moment, so not while someone types.
        std::thread::spawn(zones::prepare);
    }

    fn opened(&self) {
        self.timers.wake();
    }
    fn closed(&self) {
        self.timers.wake();
    }

    fn commands(&self) -> Vec<CommandInfo> {
        let info = |name: &str, usage: &str, about: &str| CommandInfo { name: name.into(), usage: usage.into(), about: about.into() };
        vec![
            info("$", "<command>", "Run a command in your shell. Its output goes into the log"),
            info("calc", "<sum>", "Calculate. Also without the word: 18 * 1.21, 20% of 50, sqrt(2), 255 in hex"),
            info("convert", "<amount> to <unit>", "Convert units. Also without the word: 5 ft 3 in to cm, 20 c to f, 1 GB in MiB"),
            info("date", "[<date>]", "A date, or a sum with dates: next friday, today + 3 weeks, days until 24 dec"),
            info("time", "[<city>]", "The time here or in another place: time tokyo, 15:00 london in new york"),
            info("timer", "[<length> [<name>] | stop [<name>]]", "Count down in the log: timer 10m tea. Alone, it lists all"),
            info("remind", "<when> <what>", "At a time: remind 15:30 call. Again and again: remind every mon 18:00 bins"),
            info(
                "reminders",
                "[past | change <name> <when> | remove <name> | undo]",
                "All that will come, or with “past” those that went off. Also: snooze 20m, done, past clear",
            ),
            info(
                "alarm",
                "[<when> [<name>] | stop]",
                "Rings each minute until you stop it, at most 10 minutes: alarm 7:00. A sleeping computer isn't woken",
            ),
            info("stopwatch", "[<name>]", "Count up until you stop it"),
        ]
    }

    fn search(&self, query: &Query) -> Vec<Item> {
        let item = |id: &str, icon: &str, kind, title: String, subtitle: &str, action, more| Item {
            id: id.into(),
            title,
            subtitle: subtitle.into(),
            icon: Icon::Builtin(icon.into()),
            kind,
            matched: vec![],
            score: 2000,
            action,
            more,
            choice: Default::default(),
            provider: String::new(),
        };
        if let Some(command) = shell_command(&query.text) {
            let (title, action) = match command {
                "" => ("Type a shell command".into(), Action::Fill("$ ".into())),
                _ => (command.into(), Action::Run(format!("$ {command}"))),
            };
            return vec![item("shell", "terminal", Kind::Command, title, "Runs in your shell, output goes into the log", action, vec![])];
        }
        let text = query.text.trim();
        let (word, rest) = text.split_once(' ').unwrap_or_default();
        if let Some((title, about)) = timers::preview(word, rest) {
            // The space in front goes with it, so that a private one stays private.
            return vec![item("reminder", "history", Kind::Event, title, &about, Action::Run(query.text.trim_end().into()), vec![])];
        }
        let (a, line) = match asked(word, rest) {
            Some(Ok(a)) => (a, text),
            _ => {
                let Some(Ok(a)) = answer(text, true) else { return vec![] };
                // Of "1000 * 1.5 +" only the finished part can be run.
                let parts = text.char_indices().rev().map(|(i, c)| text[..i + c.len_utf8()].trim_end());
                (a, parts.into_iter().find(|part| answer(part, false).is_some()).unwrap_or(text))
            }
        };
        let more = std::iter::once(("Copy".into(), a.copied)).chain(a.more).map(|(name, text)| (name, Action::Copy(text))).collect();
        vec![item("answer", "sum", Kind::Answer, a.shown, &a.about, Action::Run(line.into()), more)]
    }

    /// "remind done #17" is over when it has run.
    fn keeps(&self, line: &str) -> bool {
        let (word, rest) = line.trim().split_once(' ').unwrap_or((line, ""));
        !(timed(word) && timers::by_number(word, rest))
    }

    fn accepts(&self, line: &str) -> bool {
        shell_command(line).is_some() || answer(line, false).is_some()
    }

    fn private(&self, command: &str) -> bool {
        let (word, rest) = command.split_once(char::is_whitespace).unwrap_or((command, ""));
        timed(word) && self.timers.private(word, rest)
    }

    fn due(&self, from: i64, to: i64) -> Vec<Due> {
        self.timers.due(from, to)
    }

    fn save(&self, folder: &Path) -> Result<Option<String>, String> {
        self.timers.back_up(folder)
    }
    fn look(&self, folder: &Path) -> Result<Vec<Found>, String> {
        self.timers.look(folder)
    }
    fn restore(&self, folder: &Path, wanted: &[String], keep: &Keep) -> Result<Option<String>, String> {
        self.timers.restore(folder, &|id| wanted.iter().any(|w| w == id), keep)
    }
    fn undo(&self, from: &Path, keep: &Keep) -> Result<Option<String>, String> {
        self.timers.take_back(from, keep)
    }

    /// The reminders, without those of private lines. Who asks has to know whether it may.
    fn answer(&self, what: &str, data: &Value) -> Option<Result<Value, String>> {
        match what {
            "reminders" => Some(Ok(self.timers.list_for_others())),
            "reminders.add" => Some(self.timers.add_for_others(data)),
            _ => None,
        }
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        if let Some(command) = shell_command(&call.line) {
            return self.shell.run(command, call.input.as_deref(), out);
        }
        if timed(&call.name) {
            return self.timers.run(call, out);
        }
        let found = if call.name.is_empty() {
            answer(&call.line, false)
        } else {
            // "$ cat amounts | convert" asks about what comes through the pipe.
            asked(&call.name, call.input.as_deref().filter(|_| call.rest.is_empty()).unwrap_or(&call.rest))
        };
        let found = found.ok_or_else(|| format!("“{}” can't be calculated", call.line))??;
        out.big(&found.shown);
        if found.explain {
            out.dim(&found.about);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::{Block, Engine, State, store::Memory};

    fn tools() -> Tools {
        Tools::new(std::env::temp_dir().join("tools-test-timers.json"), Shell::new("/bin/sh".into(), std::env::temp_dir()))
    }

    #[test]
    fn nothing_outlives_the_launcher() {
        let (engine, _events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(tools())]);
        engine
            .submit(
                "$ trap '' TERM; timeout 60 sh -c \"trap '' TERM; echo \\$\\$; sleep 60; sleep 60\" & echo $$; while :; do sleep 0.2; done",
            )
            .unwrap();
        let pids = || -> Vec<String> {
            let log = engine.log(None, 1);
            let Some(Block::Output(lines)) = log[0].blocks.first() else { return vec![] };
            lines.iter().map(launcher_core::Line::text).collect()
        };
        while pids().len() < 2 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // Z and X are dead: nobody has asked how it ended yet, or somebody is doing it right now.
        let dead = |stat: &String| [") Z ", ") X "].iter().any(|state| stat.contains(state));
        let alive = || -> Vec<String> {
            pids().iter().filter_map(|pid| std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()).filter(|s| !dead(s)).collect()
        };
        assert_eq!(alive().len(), 2);
        engine.end();
        assert_eq!(alive(), [""; 0]);
    }

    #[test]
    fn through_the_engine() {
        let tools = tools();
        let first = |text: &str| tools.search(&Query::new(text)).into_iter().next();
        let item = first("1000 * 1.5 +").unwrap();
        assert_eq!((item.title.as_str(), item.score, item.action), ("1,500", 2000, Action::Run("1000 * 1.5".into())));
        assert_eq!(item.more, [("Copy".into(), Action::Copy("1500".into()))]);
        assert_eq!(first("5 mi to km").unwrap().more.len(), 2);
        assert_eq!(first("$ ls  -l").unwrap().action, Action::Run("$ ls  -l".into()));
        assert_eq!(first("$").unwrap().action, Action::Fill("$ ".into()));
        assert_eq!((first("firefox"), first(""), first("1/0")), (None, None, None));
        for (text, title) in [
            ("5 mi to km", "8.04672 km"),
            ("calc 42", "42"),
            ("convert 1 kg to g", "1,000 g"),
            ("time 15:00 utc to gmt", "15:00"),
            ("days until today", "0 days"),
        ] {
            assert_eq!(first(text).map(|i| i.title).as_deref(), Some(title), "{text}");
        }

        let (engine, _events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(tools)]);
        for (line, state, block) in [
            ("100/8", State::Done, Block::Big("12.5".into())),
            ("calc 6*7 | calc", State::Done, Block::Big("42".into())),
            ("timer", State::Done, Block::Text(vec![launcher_core::Line::plain("No timers and no reminders")])),
            ("calc pi", State::Done, Block::Big("3.1415926536".into())),
            ("convert 1 GB to MB", State::Done, Block::Big("1,000 MB".into())),
            ("date 24 dec 2026", State::Done, Block::Big("Thursday 24 December 2026".into())),
            ("$ echo hi && echo there | tr a-z A-Z", State::Done, Block::Output(["hi", "THERE"].map(launcher_core::Line::plain).into())),
        ] {
            let id = engine.submit(line).unwrap();
            while engine.running().contains(&id) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let entry = engine.log(None, 1).remove(0);
            assert_eq!((entry.state, &entry.blocks[0]), (state, &block), "{line}");
        }
        for (line, error) in [
            ("1/0", "divided by 0"),
            ("5 km to kg", "one is length"),
            ("time nowhere", "No city"),
            ("convert x", "Write it like this"),
            ("calc", "Write a sum"),
            ("date x", "isn't a date"),
            ("timer soon", "timer 10m tea"),
            ("remind x", "remind 15:30 call"),
            ("stopwatch stop", "Nothing to stop"),
        ] {
            let id = engine.submit(line).unwrap();
            while engine.running().contains(&id) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let State::Failed(why) = engine.log(None, 1).remove(0).state else { panic!("{line}") };
            assert!(why.contains(error), "{line}: {why}");
        }
    }
}
