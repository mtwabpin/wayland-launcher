//! What a search returns.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// Stable between searches, so the selection can stay on it: "firefox.desktop", "command:theme".
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub icon: Icon,
    pub kind: Kind,
    /// Which characters of the title matched, as character positions. The window highlights them.
    #[serde(default)]
    pub matched: Vec<u32>,
    /// Higher comes first. 0..=1000 for an ordinary match; an answer to a sum uses 2000, an exact command name 1500.
    /// Below zero: always at the end, and never cut off.
    pub score: i32,
    /// What Enter does.
    pub action: Action,
    /// Other things to do with it, shown in the action menu.
    #[serde(default)]
    pub more: Vec<(String, Action)>,
    /// Filled in by the engine: the provider that made it.
    #[serde(default)]
    pub provider: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    App,
    Command,
    Answer,
    File,
    Window,
    History,
    Plugin,
    /// Sends what was typed to the internet. Never chosen by itself, not even when it is the only result: somebody may have typed a password
    /// or a mistyped command. Only the arrow keys, a click or a command such as "web …" do that.
    Web,
    Wallpaper,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Icon {
    #[default]
    None,
    /// One of the window's own line icons: "command", "sum", "terminal", "window", "file", "plugin", "history".
    Builtin(String),
    /// An SVG or PNG file. Whoever makes the item looks up theme icons, not the window.
    File(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// Hand this back to the provider that made the item: `Provider::activate`.
    Activate(Value),
    /// Run this line as if it had been typed.
    Run(String),
    /// Put this text into the prompt.
    Fill(String),
    Copy(String),
}
