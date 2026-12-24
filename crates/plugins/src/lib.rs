//! Plugins: folders with a `plugin.toml` and Lua or JavaScript. Each run is a process of its own in a sandbox, which can only ask the
//! launcher for things; the launcher checks what the user allowed and does them.
mod db;
mod exec;
mod files;
mod http;
mod manifest;
mod names;
pub mod process;
mod proto;
mod time;
pub mod worker;
