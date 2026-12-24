//! Plugins: folders with a `plugin.toml` and Lua or JavaScript. Each run is a process of its own in a sandbox, which can only ask the
//! launcher for things; the launcher checks what the user allowed and does them.
mod api;
mod background;
mod db;
mod exec;
mod files;
mod host;
mod http;
mod manage;
mod manifest;
mod names;
mod permissions;
mod plugins;
#[cfg(feature = "testing")]
pub mod process;
#[cfg(not(feature = "testing"))]
mod process;
mod proto;
mod run;
mod screen;
mod templates;
mod time;
mod values;
pub mod worker;

pub use http::Http;
pub use plugins::{Options, Plugins};

/// The provider's name in the engine.
pub const ID: &str = "plugins";
