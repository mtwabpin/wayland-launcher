//! Plugins: folders with a `plugin.toml` and Lua or JavaScript. Each run is a process of its own in a sandbox, which can only ask the
//! launcher for things; the launcher checks what the user allowed and does them.
mod api;
mod ask;
mod background;
mod base;
mod catalogue;
mod db;
mod exec;
mod files;
mod forms;
mod hint;
mod host;
mod keys;
pub mod kolahal;
mod later;
mod lists;
mod manage;
mod manifest;
mod outside;
mod page;
mod permissions;
mod pictures;
mod places;
mod plugins;
#[cfg(feature = "testing")]
pub mod process;
#[cfg(not(feature = "testing"))]
mod process;
mod run;
mod saved;
mod screen;
mod templates;
#[cfg(feature = "testing")]
pub mod testing;
mod time;
mod values;

#[cfg(feature = "testing")]
pub use catalogue::{LIST, checksum};
pub use files::User;
pub use launcher_http::Http;
pub use plugins::{OFF, Off, Options, Plugins};

/// The provider's name in the engine.
pub const ID: &str = launcher_core::PLUGINS;
