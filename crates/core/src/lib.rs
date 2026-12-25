//! Everything the parts of the launcher share: the types they exchange, the engine that connects them, and the messages between processes.
//! No GPUI, no Wayland. Almost every other crate builds on this one, so a change to an interface here is felt everywhere.
#![deny(clippy::print_stderr)] // Use `complain`.
pub mod alarm;
pub mod commands;
pub mod config;
pub mod database;
pub mod due;
pub mod engine;
pub mod entry;
pub mod find;
pub mod ipc;
pub mod item;
pub mod matching;
pub mod page;
mod parse;
pub mod paths;
pub mod provider;
mod running;
pub mod saved;
pub mod secrets;
pub mod server;
pub mod settings;
pub mod store;
#[cfg(test)]
mod testing;
pub mod theme;
mod turn;
pub mod watch;

pub use alarm::Alarm;
pub use commands::Commands;
pub use database::Database;
pub use due::{Due, DueKind};
pub use engine::{By, Engine, Event, Status};
pub use entry::{Block, Entry, EntryId, Line, Source, Span, State, Tone};
pub use find::{Filter, Find, Hits};
pub use item::{Action, Choice, Icon, Item, Kind};
pub use page::{Page, PageEvent};
pub use provider::{Activation, After, Call, CommandInfo, Found, Output, Provider, Query};
pub use secrets::{Secret, Secrets};
pub use settings::Settings;
pub use store::Store;

/// The working title. Config folder, socket, window namespace and texts all come from here, so that a new name is one change
/// (and the binary names in crates/cli, crates/ui and crates/wallpaper).
pub const NAME: &str = "launcher";

/// The provider that all plugins share. Some rules are stricter for it, so there is only one place where it is spelled.
pub const PLUGINS: &str = "plugins";

/// Say something on stderr, in everything that stays running. `eprintln!` panics when it can't write, for example on a full disk.
pub fn complain(what: impl std::fmt::Display) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{NAME}: {what}");
}

/// Lock this, also after a panic of a thread that had it locked. Rust remembers such a panic, because the value may be changed only by half,
/// and `lock().unwrap()` panics from then on. This is for values that are changed in one step or don't matter much, such as a count or a
/// picture: one call that crashed must not make all later ones fail. Never use it for permissions in memory: there, failing is the safe way.
pub fn lock<T>(what: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    what.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// An error begins with a capital letter, unless its first word has a spelling of its own, like a file.
pub fn sentence(text: &str) -> String {
    let word = text.split(' ').next().unwrap_or_default();
    let mut rest = text.chars();
    match rest.next() {
        Some(first) if word.chars().all(|c| c.is_lowercase() || "'’".contains(c)) => first.to_uppercase().chain(rest).collect(),
        _ => text.into(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn errors_are_sentences() {
        let sentences = ["no app fits this", "can't write", "it", "", "“loop” is new", "Zebra", "main.lua:1: no", "x-y is missing", "élan"];
        let expected = ["No app fits this", "Can't write", "It", "", "“loop” is new", "Zebra", "main.lua:1: no", "x-y is missing", "Élan"];
        assert_eq!(sentences.map(super::sentence), expected);
    }
}
