//! Colours by role, as 0xRRGGBB. The same roles go to GLSL shaders.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub name: String,
    pub light: bool,
    pub bg: u32,
    pub surface: u32,
    pub fg: u32,
    pub dim: u32,
    pub accent: u32,
    pub good: u32,
    pub warn: u32,
    pub error: u32,
    pub info: u32,
}

impl Default for Theme {
    fn default() -> Theme {
        Theme {
            name: "gruvbox".into(), light: false, bg: 0x1d2021, surface: 0x3c3836, fg: 0xfbf1c7, dim: 0xbdae93,
            accent: 0x8ec07c, good: 0xb8bb26, warn: 0xfabd2f, error: 0xfb4934, info: 0x83a598,
        }
    }
}
