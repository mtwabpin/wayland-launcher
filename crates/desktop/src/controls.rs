//! The commands that control the desktop, in groups. One provider for all: each provider costs a thread.
use launcher_core::{Call, CommandInfo, Output, Provider};

pub trait Group: Send + Sync + 'static {
    /// Name, usage, and what it is for.
    fn commands(&self) -> &[(&str, &str, &str)];
    fn run(&self, call: &Call, out: &Output) -> Result<(), String>;
}

/// A name as one word of a command line.
pub fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
}

pub struct Controls(pub Vec<Box<dyn Group>>);

impl Provider for Controls {
    fn id(&self) -> &str {
        "desktop"
    }
    fn commands(&self) -> Vec<CommandInfo> {
        let info = |(name, usage, about): &(&str, &str, &str)| CommandInfo { name: (*name).into(), usage: (*usage).into(), about: (*about).into() };
        self.0.iter().flat_map(|g| g.commands().iter().map(info)).collect()
    }
    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let group = self.0.iter().find(|g| g.commands().iter().any(|c| c.0 == call.name));
        group.ok_or_else(|| format!("“{}” isn't a command for the desktop", call.name))?.run(call, out)
    }
}
