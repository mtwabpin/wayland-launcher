//! Settings. The core track turns this into the TOML file; everyone else reads the fields.
use crate::theme::Theme;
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
}

impl Default for Config {
    fn default() -> Config {
        Config { theme: Theme::default(), glass: 0.14, aliases: BTreeMap::new(), terminal: vec![], results: 8 }
    }
}
