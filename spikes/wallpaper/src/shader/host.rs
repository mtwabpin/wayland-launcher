//! What a shader is told: theme colors, date, time and parameters. Values follow docs/mockup/app.js.

pub type Rgba = [f32; 4];

pub fn hex(s: &str) -> Option<Rgba> {
    let v = u32::from_str_radix(s.strip_prefix('#')?, 16).ok().filter(|_| s.len() == 7)?;
    Some([(v >> 16) as f32 / 255.0, (v >> 8 & 255) as f32 / 255.0, (v & 255) as f32 / 255.0, 1.0])
}

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub name: &'static str,
    pub light: bool,
    /// bg, surface, fg, dim, accent, good, warn, error, info
    pub colors: [&'static str; 9],
}

pub const COLOR_NAMES: [&str; 9] = ["bg", "surface", "fg", "dim", "accent", "good", "warn", "error", "info"];

/// THEMES in the mockup.
pub const THEMES: &[Theme] = &[
    Theme { name: "gruvbox", light: false, colors: ["#1d2021", "#3c3836", "#fbf1c7", "#bdae93", "#8ec07c", "#b8bb26", "#fabd2f", "#fb4934", "#83a598"] },
    Theme { name: "gruvbox-light", light: true, colors: ["#fbf1c7", "#ebdbb2", "#3c3836", "#665c54", "#3a6e4d", "#79740e", "#b57614", "#9d0006", "#076678"] },
    Theme { name: "nord", light: false, colors: ["#2e3440", "#434c5e", "#eceff4", "#b4bfd0", "#88c0d0", "#a3be8c", "#ebcb8b", "#bf616a", "#81a1c1"] },
    Theme { name: "rose-pine", light: false, colors: ["#191724", "#2f2b41", "#e0def4", "#a9a5c4", "#ebbcba", "#9ccfd8", "#f6c177", "#eb6f92", "#c4a7e7"] },
];

impl Theme {
    pub fn named(name: &str) -> Result<Theme, String> {
        THEMES.iter().find(|t| t.name == name).copied().ok_or_else(|| format!("no theme {name}. There are {}", THEMES.iter().map(|t| t.name).collect::<Vec<_>>().join(", ")))
    }
    pub fn color(&self, i: usize) -> Rgba {
        hex(self.colors[i]).expect("theme colors are valid")
    }
    pub fn bg(&self) -> Rgba {
        self.color(0)
    }
}

/// The mockup's own values for parameters that follow live data a fresh launcher doesn't have yet (DEFAULTS).
pub fn sample_value(shader: &str, param: &str) -> Option<f32> {
    let i = param.strip_prefix('d')?.parse::<usize>().ok()?.checked_sub(1)?;
    (shader == "windows").then(|| [0.4, 0.7, 0.3, 0.8, 0.5, 0.6, 0.9].get(i).copied())?
}

/// Everything one picture depends on, apart from the shader.
#[derive(Debug, Clone)]
pub struct Frame<'a> {
    pub width: u32,
    pub height: u32,
    /// Animation time in seconds.
    pub time: f64,
    /// Year, month from 1, day, seconds since midnight.
    pub date: [f32; 4],
    pub theme: Theme,
    /// Parameter values the user or a plugin set. The others keep their default.
    pub params: &'a [(String, f32)],
}

/// Local date, or today at `hour` when that is given, so a picture can be repeated.
pub fn date(hour: Option<f32>) -> [f32; 4] {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        libc::localtime_r(&now, &mut tm);
    }
    let seconds = hour.map_or((tm.tm_hour * 3600 + tm.tm_min * 60 + tm.tm_sec) as f32, |h| h * 3600.0);
    [tm.tm_year as f32 + 1900.0, tm.tm_mon as f32 + 1.0, tm.tm_mday as f32, seconds]
}
