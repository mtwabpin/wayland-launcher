//! The settings, as all parts of the launcher read them. `settings.rs` fills them in from the files of the user.
use crate::theme::Theme;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub theme: Theme,
    /// How much of the background shows through the panel: 0.0 to 1.0. The mockup uses 0.14.
    pub glass: f32,
    /// Short word to the line it stands for: gs = "$ git status".
    pub aliases: BTreeMap<String, String>,
    /// The terminal for programs that need one, with its arguments. Empty: find one.
    pub terminal: Vec<String>,
    /// How many results to show.
    pub results: usize,
    /// Where to search the web, with %s for the words. Empty: nowhere.
    pub web_search: String,
    /// Keep a history of the clipboard, in memory only. Passwords stay out only when the program they come from marks them as secret: some
    /// password managers don't.
    pub clipboard: bool,
    /// Run plugins, once the user has added them and agreed to what they ask for. Off: nothing of a plugin is read or started.
    pub plugins: bool,
    pub wallpaper: Power,
    pub files: Files,
}

/// Where `find` looks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Files {
    /// Full paths, or below the home folder: "~/Documents". None: the user's own folders, such as Documents and Downloads.
    pub folders: Option<Vec<String>>,
}

/// How much the wallpaper may cost.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Power {
    /// Frames a second at most, for every shader.
    pub max_fps: u32,
    pub battery: OnBattery,
    /// Stop after this many seconds without input. 0: never.
    pub idle: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnBattery {
    #[default]
    Still,
    Slow,
    Full,
}

impl Default for Power {
    fn default() -> Power {
        Power { max_fps: 60, battery: OnBattery::Still, idle: 300 }
    }
}

impl Default for Config {
    fn default() -> Config {
        Config {
            theme: Theme::default(),
            glass: 0.14,
            aliases: BTreeMap::new(),
            terminal: vec![],
            results: 8,
            web_search: "https://duckduckgo.com/?q=%s".into(),
            clipboard: false,
            plugins: true,
            wallpaper: Power::default(),
            files: Files::default(),
        }
    }
}
