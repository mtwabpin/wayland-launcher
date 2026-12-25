//! The commands that control the desktop, in groups. One provider for all: each provider costs a thread.
use launcher_core::config::Config;
use launcher_core::{Action, Activation, After, Call, CommandInfo, Engine, Icon, Item, Kind, Output, Provider, Query};
use serde_json::Value;
use std::sync::{Arc, Weak};

pub trait Group: Send + Sync + 'static {
    fn start(&self, _engine: &Weak<Engine>) {}
    /// See `Provider::configure`.
    fn configure(&self, _config: &Arc<Config>) {}
    /// See `Provider::private`.
    fn private(&self, _command: &str) -> bool {
        false
    }
    /// See `Provider::keeps`.
    fn keeps(&self, _line: &str) -> bool {
        true
    }
    /// See `Provider::search`.
    fn search(&self, _text: &str) -> Vec<Item> {
        vec![]
    }
    /// See `Provider::activate`. None: this item isn't from here.
    fn activate(&self, _data: &Value) -> Option<Result<After, String>> {
        None
    }
    /// See `Provider::accepts`.
    fn accepts(&self, _line: &str) -> bool {
        false
    }
    /// See `Provider::closed`.
    fn closed(&self) {}
    /// Name, usage, and what it is for.
    fn commands(&self) -> &[(&str, &str, &str)];
    /// Whether it runs this command. The first group that says yes does, so one can take a part of what another one offers.
    fn wants(&self, call: &Call) -> bool {
        self.commands().iter().any(|c| c.0 == call.name)
    }
    fn run(&self, call: &Call, out: &Output) -> Result<(), String>;
}

/// A name as one word of a command line.
pub fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A line of a list: Enter runs the command with the name.
pub fn row(command: &str, name: &str, about: String) -> Item {
    Item {
        id: format!("{command}:{name}"),
        title: name.into(),
        subtitle: about,
        icon: Icon::Builtin("command".into()),
        kind: Kind::Command,
        matched: vec![],
        score: 0,
        action: Action::Run(format!("{command} {}", quoted(name))),
        more: vec![],
        choice: Default::default(),
        provider: String::new(),
    }
}

/// The one with this name, or the first that has all words of it.
pub fn called<'a, T>(all: &'a [T], name: impl Fn(&T) -> &str, text: &str) -> Option<&'a T> {
    let small = text.to_lowercase();
    let has = |t: &&T| small.split_whitespace().all(|word| name(t).to_lowercase().contains(word));
    all.iter().find(|t| name(t).to_lowercase() == small).or_else(|| all.iter().find(has))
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
    fn configure(&self, config: &Arc<Config>) {
        self.0.iter().for_each(|g| g.configure(config));
    }
    fn private(&self, command: &str) -> bool {
        self.0.iter().any(|g| g.private(command))
    }
    fn keeps(&self, line: &str) -> bool {
        self.0.iter().all(|g| g.keeps(line))
    }
    fn commands(&self) -> Vec<CommandInfo> {
        let info = |(name, usage, about): &(&str, &str, &str)| CommandInfo {
            name: (*name).into(),
            usage: (*usage).into(),
            about: (*about).into(),
        };
        self.0.iter().flat_map(|g| g.commands().iter().map(info)).collect()
    }
    fn search(&self, query: &Query) -> Vec<Item> {
        self.0.iter().flat_map(|g| g.search(query.text.trim())).collect()
    }
    fn activate(&self, data: &Value, _: &Activation) -> Result<After, String> {
        self.0.iter().find_map(|g| g.activate(data)).unwrap_or_else(|| Err("This can't be opened".into()))
    }
    fn accepts(&self, line: &str) -> bool {
        self.0.iter().any(|g| g.accepts(line))
    }
    fn closed(&self) {
        self.0.iter().for_each(|g| g.closed());
    }
    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let mine = |g: &dyn Group| if call.name.is_empty() { g.accepts(&call.line) } else { g.wants(call) };
        let group = self.0.iter().map(|g| &**g).find(|g| mine(*g));
        group.ok_or_else(|| format!("“{}” isn't a command for the desktop", call.name))?.run(call, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[rustfmt::skip]
    fn percents() {
        for (text, now, want) in [
            ("30", 50, Some(30)), ("30%", 50, Some(30)), ("+5", 50, Some(55)), ("+ 5 %", 98, Some(100)), ("-5", 3, Some(0)), ("0", 9, Some(0)),
            ("100", 0, Some(100)), ("101", 0, None), ("loud", 0, None), ("", 0, None), ("+", 0, None), ("--5", 9, None), ("+4294967295", 9, None), ("1.5", 0, None),
        ] {
            assert_eq!(percent(text, now), want, "{text}");
        }
    }
}
