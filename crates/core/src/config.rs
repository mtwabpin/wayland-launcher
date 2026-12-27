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
    pub font: Font,
    pub window: Window,
    /// More searches of the web, each a command: yt = "https://www.youtube.com/results?search_query=%s". Those that come with the launcher are
    /// in there from the start, and an empty address takes one away.
    pub searches: BTreeMap<String, String>,
    /// Commands that nobody runs, by name, but for `ALWAYS_ON`.
    pub commands_off: Vec<String>,
    pub calendar: Calendar,
    pub backup: Backup,
    /// Where `plugin get` finds plugins, besides the launcher's own list.
    pub catalogues: Vec<String>,
    pub notifications: Notifications,
    pub screen_time: ScreenTime,
    /// The page with 2FA codes. Off: the keyring isn't even asked.
    pub codes: bool,
}

/// What the window shows, and where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    /// The row of apps below an empty prompt.
    pub apps: Apps,
    /// Where the lines of plugins are.
    pub lines: Lines,
    /// Ids of plugins whose line is only on the page `status`, whatever `lines` says.
    pub lines_off: Vec<String>,
    /// How much of the log is below an empty prompt.
    pub log: Shown,
    /// The last line, with the keys.
    pub keys: bool,
    /// What helps somebody who is new: the text in an empty prompt, and in an empty log what it is for, with examples.
    pub hints: bool,
    /// In the pixels of a screen with the scale 1, at most what fits.
    pub width: u32,
    pub place: Place,
    /// Some of `RESULTS` that never show up while something is typed. A command that was typed in full still does, because Enter runs it.
    pub hide: Vec<String>,
    /// Some of `RESULTS`, but for "web": these come first, in this order. Empty: whatever fits best.
    pub order: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Apps {
    #[default]
    Off,
    /// Only those of `pin`.
    Pinned,
    /// Those of `pin`, and then the most used ones.
    Used,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lines {
    /// Only on the page `status`.
    #[default]
    Page,
    /// One of them in the last line of the window.
    Bottom,
    /// Above the log.
    Log,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shown {
    #[default]
    Whole,
    /// Only the newest entry.
    Last,
    /// Only what is run while the window is there.
    Off,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    #[default]
    Middle,
    Top,
}

/// What can show up while something is typed. "plugins" are their results and their commands. Sums, dates and reminders always show up.
pub const RESULTS: [&str; 6] = ["apps", "windows", "commands", "plugins", "files", "web"];

/// Empty names: the fonts that come with the launcher.
#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    /// For the prompt, the log and code.
    pub mono: String,
    /// For names and texts.
    pub sans: String,
    /// 1.0 is the size of the mockup.
    pub size: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Calendar {
    /// Files and folders with .ics files, and https addresses. An address may have a key in it, so it is shown only in part and stays out of the
    /// backup.
    pub sources: Vec<String>,
    /// How many days `agenda` shows.
    pub days: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Backup {
    /// "~/Backups". Empty: nowhere, and then there is no schedule either.
    pub folder: String,
    pub every: Every,
    /// How many files stay.
    pub keep: u32,
    /// Whether the log and the history go into it.
    pub log: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Every {
    #[default]
    Off,
    Daily,
    Weekly,
}

/// Everything here is off until the user switches it on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notifications {
    /// Show the notifications of apps in the log, only in memory.
    pub log: bool,
    /// Keep them on the disk too.
    pub disk: bool,
    /// Ids of apps whose notifications don't come into the log.
    pub mute: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScreenTime {
    pub on: bool,
    /// Minutes a day after which it says so. 0: never.
    pub limit: u32,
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

/// Commands that can't be switched off: without them nobody finds the way back.
pub const ALWAYS_ON: [&str; 6] = ["help", "config", "settings", "plugin", "backup", "undo"];

/// Those that come with the launcher.
pub const SEARCHES: [(&str, &str); 3] = [
    ("maps", "https://www.openstreetmap.org/search?query=%s"),
    ("wiki", "https://en.wikipedia.org/wiki/Special:Search?search=%s"),
    ("yt", "https://www.youtube.com/results?search_query=%s"),
];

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
            font: Font { mono: String::new(), sans: String::new(), size: 1.0 },
            window: Window {
                apps: Apps::Off,
                lines: Lines::Page,
                lines_off: vec![],
                log: Shown::Whole,
                keys: true,
                hints: false,
                width: 840,
                place: Place::Middle,
                hide: vec![],
                order: vec![],
            },
            searches: SEARCHES.map(|(name, address)| (name.into(), address.into())).into(),
            commands_off: vec![],
            calendar: Calendar { sources: vec![], days: 3 },
            backup: Backup { folder: String::new(), every: Every::Off, keep: 5, log: true },
            catalogues: vec![],
            notifications: Notifications::default(),
            screen_time: ScreenTime::default(),
            codes: false,
        }
    }
}
