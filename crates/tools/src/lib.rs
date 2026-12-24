//! Tools: calculator, units, dates, timers, and shell commands with "$".
use launcher_core::{Action, Call, CommandInfo, Icon, Item, Kind, Output, Provider, Query};

mod ansi;
pub mod shell;

#[derive(Default)]
pub struct Tools;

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
        let Some(command) = shell_command(&query.text) else { return vec![] };
        let (title, action) = match command {
            "" => ("Type a shell command".into(), Action::Fill("$ ".into())),
            _ => (command.into(), Action::Run(format!("$ {command}"))),
        };
        vec![Item {
            id: "shell".into(), title, subtitle: "Runs in your shell, output goes into the log".into(), icon: Icon::Builtin("terminal".into()),
            kind: Kind::Command, matched: vec![], score: 2000, action, more: vec![], provider: String::new(),
        }]
    }

    fn accepts(&self, line: &str) -> bool {
        shell_command(line).is_some()
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        match shell_command(&call.line) {
            Some(command) => shell::Shell::default().run(command, call.input.as_deref(), out),
            None => Err(format!("“{}” isn't something to calculate", call.line)),
        }
    }
}
