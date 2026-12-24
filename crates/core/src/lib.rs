//! Everything the parts of the launcher share: the types they exchange, the engine that connects them, and the messages between processes.
//! No GPUI, no Wayland. Interfaces here change only by agreement between all tracks.
#![deny(clippy::print_stderr)] // Use `complain`.
pub mod commands;
pub mod config;
pub mod database;
pub mod engine;
pub mod entry;
pub mod ipc;
pub mod item;
pub mod matching;
pub mod page;
mod parse;
pub mod paths;
pub mod provider;
mod running;
pub mod server;
pub mod settings;
pub mod store;
#[cfg(test)]
mod testing;
pub mod theme;
pub mod watch;

pub use engine::{Engine, Event};
pub use commands::Commands;
pub use database::Database;
pub use entry::{Block, Entry, EntryId, Line, Source, Span, State, Tone};
pub use item::{Action, Icon, Item, Kind};
pub use page::{Page, PageEvent};
pub use provider::{Activation, After, Call, CommandInfo, Output, Provider, Query};
pub use settings::Settings;
pub use store::Store;

/// The working title. Config folder, socket, window namespace and texts all come from here, so that a new name is one change
/// (and the binary names in crates/cli, crates/ui and crates/wallpaper).
pub const NAME: &str = "launcher";

/// Say something on stderr, in everything that stays running. `eprintln!` panics when it can't write, for example on a full disk.
pub fn complain(what: impl std::fmt::Display) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{NAME}: {what}");
}
