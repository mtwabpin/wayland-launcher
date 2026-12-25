//! Colours by role, as 0xRRGGBB. The same roles go to GLSL shaders.
use serde::{Deserialize, Serialize};

/// A theme that was saved before there was a certain colour gets the one of the default theme for it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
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
        Theme::built_in().remove(0)
    }
}

impl Theme {
    /// The names of the colours, in this order: in a theme file, and as uniforms in a shader.
    pub const COLOURS: [&str; 9] = ["bg", "surface", "fg", "dim", "accent", "good", "warn", "error", "info"];

    /// The first one is the default.
    pub fn built_in() -> Vec<Theme> {
        let theme = |name: &str, light, [bg, surface, fg, dim, accent, good, warn, error, info]: [u32; 9]| Theme {
            name: name.into(),
            light,
            bg,
            surface,
            fg,
            dim,
            accent,
            good,
            warn,
            error,
            info,
        };
        vec![
            theme("gruvbox", false, [0x1d2021, 0x3c3836, 0xfbf1c7, 0xbdae93, 0x8ec07c, 0xb8bb26, 0xfabd2f, 0xfb4934, 0x83a598]),
            theme("gruvbox-light", true, [0xfbf1c7, 0xebdbb2, 0x3c3836, 0x665c54, 0x3a6e4d, 0x79740e, 0xb57614, 0x9d0006, 0x076678]),
            theme("nord", false, [0x2e3440, 0x434c5e, 0xeceff4, 0xb4bfd0, 0x88c0d0, 0xa3be8c, 0xebcb8b, 0xbf616a, 0x81a1c1]),
            theme("rose-pine", false, [0x191724, 0x2f2b41, 0xe0def4, 0xa9a5c4, 0xebbcba, 0x9ccfd8, 0xf6c177, 0xeb6f92, 0xc4a7e7]),
        ]
    }

    pub fn colour(&mut self, name: &str) -> Option<&mut u32> {
        Some(match name {
            "bg" => &mut self.bg,
            "surface" => &mut self.surface,
            "fg" => &mut self.fg,
            "dim" => &mut self.dim,
            "accent" => &mut self.accent,
            "good" => &mut self.good,
            "warn" => &mut self.warn,
            "error" => &mut self.error,
            "info" => &mut self.info,
            _ => return None,
        })
    }
}
