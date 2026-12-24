//! The commands that control the desktop, in groups. One provider for all: each provider costs a thread.
use launcher_core::{Call, CommandInfo, Engine, Output, Provider};
use std::sync::Weak;

pub trait Group: Send + Sync + 'static {
    fn start(&self, _engine: &Weak<Engine>) {}
    /// Name, usage, and what it is for.
    fn commands(&self) -> &[(&str, &str, &str)];
    fn run(&self, call: &Call, out: &Output) -> Result<(), String>;
}

/// A name as one word of a command line.
pub fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The new value for "30", "30%", "+5" or "-5". Steps start from the present one.
pub fn percent(text: &str, now: u32) -> Option<u32> {
    let text = text.trim_end_matches('%').trim();
    let step = |sign: char| text.strip_prefix(sign)?.trim().parse::<u32>().ok().filter(|n| *n <= 100);
    match (step('+'), step('-')) {
        (Some(n), _) => Some((now + n).min(100)),
        (_, Some(n)) => Some(now.saturating_sub(n)),
        _ => text.parse().ok().filter(|n| *n <= 100),
    }
}

pub struct Controls(pub Vec<Box<dyn Group>>);

impl Provider for Controls {
    fn id(&self) -> &str {
        "desktop"
    }
    fn start(&self, engine: Weak<Engine>) {
        self.0.iter().for_each(|g| g.start(&engine));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percents() {
        for (text, now, want) in [
            ("30", 50, Some(30)), ("30%", 50, Some(30)), ("+5", 50, Some(55)), ("+ 5 %", 98, Some(100)), ("-5", 3, Some(0)), ("0", 9, Some(0)),
            ("100", 0, Some(100)), ("101", 0, None), ("loud", 0, None), ("", 0, None), ("+", 0, None), ("--5", 9, None), ("+4294967295", 9, None), ("1.5", 0, None),
        ] {
            assert_eq!(percent(text, now), want, "{text}");
        }
    }
}
