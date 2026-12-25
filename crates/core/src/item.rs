//! What a search returns.
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;
use std::path::{Path, PathBuf};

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
    /// Higher comes first. 0..=1000 for an ordinary match; an answer to a sum uses 2000, an app whose whole name was typed 1600 if that has
    /// several words, and a command 1500.
    /// Below zero: always at the end, and never cut off.
    pub score: i32,
    /// What Enter does.
    pub action: Action,
    /// Other things to do with it, shown in the action menu.
    #[serde(default)]
    pub more: Vec<(String, Action)>,
    /// How sure Enter has to be.
    #[serde(default)]
    pub choice: Choice,
    /// Filled in by the engine: the provider that made it.
    #[serde(default)]
    pub provider: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Choice {
    /// The best result is chosen by itself.
    #[default]
    Free,
    /// Shown, but never chosen by itself: nothing is, when this is the best result. The arrow keys and the pointer can choose it. For things
    /// that fit only somehow, such as a word in the description of a command.
    ByHand,
    /// Chosen like any other, but a key counts only when this has been on the screen for a quarter of a second, and not while it is held
    /// down. For what can't be taken back.
    Careful,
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
    /// or a mistyped command. Only the arrow keys, a click or a command such as "web …" do that. So it is `Choice::ByHand` and careful too,
    /// whatever its `choice` says.
    Web,
    Wallpaper,
    /// Something with a time of its own: what is in a calendar, a reminder.
    Event,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Icon {
    #[default]
    None,
    /// One of the window's own line icons, such as "app", "command" or "file". All of them are in `ICONS` in `ui/src/look.rs`, and a name
    /// that isn't there looks like "app". An empty name: its icon isn't looked for yet, so its place stays empty.
    Builtin(String),
    /// An SVG or PNG file. Whoever makes the item looks up theme icons, not the window.
    File(#[serde(serialize_with = "lossy")] PathBuf),
}

/// JSON is always UTF-8 but the name of a file isn't, and serde refuses such a path. The signs that don't fit are replaced: then only the
/// picture is missing later, and not everything that was saved together with it.
pub(crate) fn lossy<S: Serializer>(path: &Path, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(&path.to_string_lossy())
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
