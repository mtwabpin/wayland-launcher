//! Messages to the running launcher: one JSON object per line over `paths::socket("")`, and one line back.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
pub enum Request {
    /// The token is what the compositor put into XDG_ACTIVATION_TOKEN for the key binding, if it did.
    Toggle { #[serde(default)] token: Option<String> },
    Show { #[serde(default)] token: Option<String>, #[serde(default)] text: Option<String> },
    Hide,
    /// Run a line as if typed. `wait` answers only when it has finished, with its text.
    Run { line: String, #[serde(default)] wait: bool },
    Status,
    Reload,
    Quit,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    /// The error, or the text of a command.
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub visible: bool,
}

/// Messages to the wallpaper process, the same way, over `paths::socket("wallpaper")`. The shader track owns the details.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
pub enum Wallpaper {
    /// Several reasons can hold at once ("panel", "battery"). It moves again when none is left.
    Pause { why: String },
    Resume { why: String },
    /// `shader`: a name from the gallery, a path, "color:#1d2021", "photo:/path/to/picture.jpg" or "off". Without `output`: every monitor.
    /// The same shader again only changes its parameters.
    Set {
        #[serde(default)] output: Option<String>,
        shader: String,
        #[serde(default)] params: BTreeMap<String, f32>,
        #[serde(default)] photo: Option<PathBuf>,
    },
    Power { power: crate::config::Power },
    /// Live numbers by name: "weather.rain" = 0.4. A parameter with `@follow weather.rain` takes them.
    Values { values: BTreeMap<String, f32> },
    Theme { theme: crate::theme::Theme },
    Status,
    Quit,
}
