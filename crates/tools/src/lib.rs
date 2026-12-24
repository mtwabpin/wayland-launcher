//! Tools: calculator, units, dates, timers, and shell commands with "$".
use launcher_core::{Action, Call, CommandInfo, Icon, Item, Kind, Output, Provider, Query};

mod ansi;
mod calc;
mod number;
pub mod shell;

#[derive(Default)]
pub struct Tools;

/// A question that a line asks, answered.
struct Answer {
    shown: String,
    copied: String,
    /// What kind of answer it is, in small type below it.
    about: String,
}

/// `typing` also answers what isn't quite finished. An error is a question without an answer, such as 1 / 0.
fn answer(line: &str, typing: bool) -> Option<Result<Answer, String>> {
    let sum = calc::sum(line, typing)?;
    Some(sum.map(|sum| {
        let (shown, copied) = sum.text();
        Answer { shown, copied, about: if sum.rounded() { "Sum, rounded" } else { "Sum" }.into() }
    }))
}

fn shell_command(line: &str) -> Option<&str> {
    line.trim_start().strip_prefix('$').map(str::trim)
}

impl Provider for Tools {
    fn id(&self) -> &str {
        "tools"
    }

    fn commands(&self) -> Vec<CommandInfo> {
        vec![CommandInfo { name: "$".into(), usage: "<command>".into(), about: "Run a command in your shell. Its output goes into the log".into() }]
    }

    fn search(&self, query: &Query) -> Vec<Item> {
        let item = |id: &str, icon: &str, kind, title: String, subtitle: &str, action, more| Item {
            id: id.into(), title, subtitle: subtitle.into(), icon: Icon::Builtin(icon.into()), kind, matched: vec![], score: 2000, action, more,
            provider: String::new(),
        };
        if let Some(command) = shell_command(&query.text) {
            let (title, action) = match command {
                "" => ("Type a shell command".into(), Action::Fill("$ ".into())),
                _ => (command.into(), Action::Run(format!("$ {command}"))),
            };
            return vec![item("shell", "terminal", Kind::Command, title, "Runs in your shell, output goes into the log", action, vec![])];
        }
        let Some(Ok(a)) = answer(&query.text, true) else { return vec![] };
        let more = vec![("Keep in the log".into(), Action::Run(query.text.trim().into()))];
        vec![item("answer", "sum", Kind::Answer, a.shown, &a.about, Action::Copy(a.copied), more)]
    }

    fn accepts(&self, line: &str) -> bool {
        shell_command(line).is_some() || answer(line, false).is_some()
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        if let Some(command) = shell_command(&call.line) {
            return shell::Shell::default().run(command, call.input.as_deref(), out);
        }
        let answer = answer(&call.line, false).ok_or_else(|| format!("“{}” can't be calculated", call.line))??;
        out.big(&answer.shown);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::{Block, Engine, State, store::Memory};
    use std::sync::Arc;

    #[test]
    fn through_the_engine() {
        let tools = Tools::default();
        let first = |text: &str| tools.search(&Query::new(text)).into_iter().next();
        let item = first("1000 * 1.5 +").unwrap();
        assert_eq!((item.title.as_str(), item.score, item.action), ("1,500", 2000, Action::Copy("1500".into())));
        assert_eq!(first("$ ls  -l").unwrap().action, Action::Run("$ ls  -l".into()));
        assert_eq!(first("$").unwrap().action, Action::Fill("$ ".into()));
        assert_eq!((first("firefox"), first(""), first("1/0")), (None, None, None));

        let (engine, _events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(tools)]);
        for (line, state, block) in [
            ("100/8", State::Done, Block::Big("12.5".into())),
            ("$ echo hi && echo there | tr a-z A-Z", State::Done, Block::Output(["hi", "THERE"].map(launcher_core::Line::plain).into())),
        ] {
            let id = engine.submit(line).unwrap();
            while engine.running().contains(&id) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let entry = engine.log(None, 1).remove(0);
            assert_eq!((entry.state, &entry.blocks[0]), (state, &block), "{line}");
        }
        let id = engine.submit("1/0").unwrap();
        while engine.running().contains(&id) {}
        assert_eq!(engine.log(None, 1)[0].state, State::Failed("Nothing can be divided by 0".into()));
    }
}
