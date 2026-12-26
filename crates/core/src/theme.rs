//! Colours by role, as 0xRRGGBB. The same roles go to GLSL shaders.
//!
//! Where the palettes come from. Their colours stand here in our nine roles, and some of them are a little lighter or darker than there, so that
//! text can be read everywhere: `readable::OURS` says how well, and `built_in` which ones.
//! - gruvbox: Pavel Pertsev, github.com/morhetz/gruvbox, MIT/X11
//! - gruvbox-material: Sainnhe Park, github.com/sainnhe/gruvbox-material, MIT
//! - nord: Sven Greb, nordtheme.com, MIT
//! - rose-pine, and its light version Dawn: Rosé Pine, rosepinetheme.com, MIT
//! - dracula, and its light version Alucard: Zeno Rocha, draculatheme.com, MIT
//! - solarized: Ethan Schoonover, ethanschoonover.com/solarized, MIT
//! - green, amber and mono, and which colour of the others has which role: Kolahal, GPL-3.0
pub mod colour;
pub mod readable;

pub use colour::contrast;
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
    /// What its colours depend on. Whoever knows about these looks only while the theme in use asks for it.
    #[serde(skip)]
    pub follows: Follows,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Follows {
    /// Whether the desktop wants light or dark programs.
    pub desktop: bool,
    /// The colours of the wallpaper.
    pub wallpaper: bool,
    /// The desktop hasn't said yet what it wants, so it may have other colours in a moment.
    pub guess: bool,
}

/// What themes can follow, as it is now. Until somebody says something else: a dark desktop without a wallpaper.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Around {
    /// The desktop wants light programs.
    pub light: bool,
    /// It has said so, or nobody will.
    pub known: bool,
    /// The dark and the light theme with the colours of the wallpaper.
    pub wallpaper: Option<Box<[Theme; 2]>>,
}

impl Default for Theme {
    fn default() -> Theme {
        Theme::built_in().remove(0)
    }
}

/// Three colours that are still as their makers gave them, although they can't be read well. What would be better: 0xe17f87 for nord, 0x767006 and
/// 0x996101 for gruvbox-light. The user decides.
const NORD_ERROR: u32 = 0xbf616a;
const GRUVBOX_LIGHT_GOOD: u32 = 0x79740e;
const GRUVBOX_LIGHT_WARN: u32 = 0xb57614;

/// The dark version of a theme has the plain name.
pub const LIGHT: &str = "-light";
/// The one of the two that fits the desktop.
const AUTO: &str = "-auto";
/// The theme with the colours of the wallpaper.
const WALLPAPER: &str = "wallpaper";

impl Theme {
    /// The names of the colours, in this order: in a theme file, and as uniforms in a shader.
    pub const COLOURS: [&str; 9] = ["bg", "surface", "fg", "dim", "accent", "good", "warn", "error", "info"];

    /// The first one is the default. Each has a dark and a light version.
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
            follows: Follows::default(),
        };
        // `surface` lies behind the row that is chosen, so it stands out more here than in the originals.
        vec![
            theme("gruvbox", false, [0x1d2021, 0x3c3836, 0xfbf1c7, 0xbdae93, 0x8ec07c, 0xb8bb26, 0xfabd2f, 0xfb4934, 0x83a598]),
            theme(
                "gruvbox-light",
                true,
                [0xfbf1c7, 0xebdbb2, 0x3c3836, 0x665c54, 0x3a6e4d, GRUVBOX_LIGHT_GOOD, GRUVBOX_LIGHT_WARN, 0x9d0006, 0x076678],
            ),
            theme("nord", false, [0x2e3440, 0x434c5e, 0xeceff4, 0xb4bfd0, 0x88c0d0, 0xa3be8c, 0xebcb8b, NORD_ERROR, 0x81a1c1]),
            // The accents are those of the dark one, made darker by Kolahal.
            theme("nord-light", true, [0xeceff4, 0xd8dee9, 0x2e3440, 0x616e88, 0x357587, 0x597442, 0x8d6618, 0xb54954, 0x4a7095]),
            theme("rose-pine", false, [0x191724, 0x2f2b41, 0xe0def4, 0xa9a5c4, 0xebbcba, 0x9ccfd8, 0xf6c177, 0xeb6f92, 0xc4a7e7]),
            // Only bg and good are Dawn's own, the others were made darker by Kolahal.
            theme("rose-pine-light", true, [0xfaf4ed, 0xe9dfd9, 0x464261, 0x6f6b89, 0x9c5e5b, 0x286983, 0x9d6110, 0xab526c, 0x7d649a]),
            theme("gruvbox-material", false, [0x292828, 0x45403d, 0xd4be98, 0xa89984, 0xa9b665, 0xa9b665, 0xd8a657, 0xea6962, 0x7daea3]),
            // Accent, good, warn and error are a step darker than there.
            theme(
                "gruvbox-material-light",
                true,
                [0xfbf1c7, 0xebdbb2, 0x654735, 0x7c6f64, 0x677329, 0x677329, 0x9b6102, 0xbc4646, 0x45707a],
            ),
            theme("dracula", false, [0x282a36, 0x3f4254, 0xf8f8f2, 0x8a93c2, 0x50fa7b, 0x50fa7b, 0xffb86c, 0xff5555, 0x8be9fd]),
            theme("dracula-light", true, [0xfffbeb, 0xe5dfc7, 0x1f1f1f, 0x635d97, 0x14710a, 0x14710a, 0xa34d14, 0xcb3a2a, 0x036a96]),
            // Error and info are dc322f and 268bd2 there.
            theme("solarized", false, [0x002b36, 0x0a3a46, 0x93a1a1, 0x7a9097, 0x859900, 0x859900, 0xb58900, 0xfa5149, 0x3193db]),
            // The accents are those of the dark one, a shade darker.
            theme("solarized-light", true, [0xfdf6e3, 0xe3dcc6, 0x3d525a, 0x657b83, 0x687807, 0x687807, 0x8f6c00, 0xc42d2a, 0x1f76b5]),
            theme("green", false, [0x0b0d0b, 0x232b23, 0xd7ded3, 0x7f8a7b, 0x8fd18a, 0x8fd18a, 0xf2b35b, 0xf0907d, 0x7fb8f0]),
            theme("green-light", true, [0xf3f7f1, 0xd6e2d2, 0x1e2a1d, 0x5b6957, 0x2f7d32, 0x2f7d32, 0x9a5b00, 0xb3261e, 0x1d63a8]),
            theme("amber", false, [0x0e0a05, 0x2e2413, 0xffcc80, 0xa08256, 0xffb000, 0xb5d96b, 0xff8f40, 0xff6e5a, 0xffe0a3]),
            theme("amber-light", true, [0xfff7e8, 0xeddcb6, 0x3d2a0c, 0x7e6136, 0xa05f00, 0x4e7a12, 0xb54a00, 0xb83a26, 0x7a4b00]),
            theme("mono", false, [0x000000, 0x262626, 0xe6e6e6, 0x8c8c8c, 0xffffff, 0x9fd89f, 0xffd27f, 0xff8080, 0xcccccc]),
            theme("mono-light", true, [0xffffff, 0xe2e2e2, 0x141414, 0x5e5e5e, 0x000000, 0x2e6b2e, 0x8a5600, 0xc0392b, 0x2b2b2b]),
        ]
    }

    /// Dark or light, for pictures that shall not change with the colours of the wallpaper.
    pub fn plain(light: bool) -> Theme {
        Theme::built_in().swap_remove(light as usize)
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

    /// For a list of themes.
    pub fn about(&self) -> &'static str {
        match (self.follows.desktop, self.follows.wallpaper, self.light) {
            (true, false, _) => "Light or dark like the desktop",
            (false, true, true) => "Light, with the colours of the wallpaper",
            (false, true, false) => "Dark, with the colours of the wallpaper",
            (true, true, _) => "Like the desktop and the wallpaper",
            (false, false, true) => "Light",
            (false, false, false) => "Dark",
        }
    }
}

/// All themes, in a few words: those that are pairs only once.
pub fn names(themes: &[Theme]) -> String {
    let has = |name: &str| themes.iter().any(|t| t.name == name);
    let half = |name: &str| [LIGHT, AUTO].iter().filter_map(|end| name.strip_suffix(end)).any(|n| has(n) && has(&format!("{n}{AUTO}")));
    let plain: Vec<&str> = themes.iter().map(|t| t.name.as_str()).filter(|n| !half(n)).collect();
    format!("{}. With “{LIGHT}” behind it most are light, and with “{AUTO}” like the desktop", plain.join(", "))
}

/// Adds the themes that follow something, once all others are there. Every pair, such as “nord” and “nord-light”, also one of the user's own,
/// gets “nord-auto”: the one that fits the desktop. And there is a pair with the colours of the wallpaper. A theme of the user's with such a name
/// stays.
pub fn following(themes: &mut Vec<Theme>, around: &Around) {
    let has = |all: &[Theme], name: &str| all.iter().any(|t| t.name == name);
    let pair = around.wallpaper.as_deref().cloned().unwrap_or_else(|| [Theme::plain(false), Theme::plain(true)]);
    for (theme, light) in pair.into_iter().zip([false, true]) {
        let name = format!("{WALLPAPER}{}", if light { LIGHT } else { "" });
        if !has(themes, &name) {
            themes.push(Theme { name, light, follows: Follows { wallpaper: true, ..Follows::default() }, ..theme });
        }
    }
    let mut all: Vec<Theme> = Vec::with_capacity(themes.len() * 3 / 2);
    for theme in themes.iter() {
        all.push(theme.clone());
        let Some(name) = theme.name.strip_suffix(LIGHT).filter(|_| theme.light) else { continue };
        let auto = format!("{name}{AUTO}");
        if let Some(dark) = themes.iter().find(|t| t.name == name && !t.light).filter(|_| !has(themes, &auto)) {
            let one = if around.light { theme } else { dark };
            all.push(Theme { name: auto, follows: Follows { desktop: true, guess: !around.known, ..one.follows }, ..one.clone() });
        }
    }
    *themes = all;
}

#[cfg(test)]
mod tests {
    use super::readable::{OURS, THEIRS};
    use super::*;

    #[test]
    fn everything_can_be_read_in_each_theme() {
        // These three may be as they are until the user has decided. With another number they have to be readable like all others.
        let old = [("gruvbox-light", "good", 0x79740e), ("gruvbox-light", "warn", 0xb57614), ("nord", "error", 0xbf616a)];
        let all = Theme::built_in();
        for t in &all {
            let mut bad = t.unreadable(&OURS);
            bad.retain(|(name, ..)| !old.contains(&(t.name.as_str(), name, *t.clone().colour(name).unwrap())));
            assert_eq!(bad, [], "{}", t.name);
            assert_eq!(t.clone().make_readable(&THEIRS), None, "{}: whoever starts from it hears nothing about it", t.name);
            assert_eq!(t.light, contrast(t.bg, 0) > contrast(t.bg, 0xffffff), "{}", t.name);
            assert_eq!(t.light, t.name.ends_with(LIGHT), "{}", t.name);
            let row = contrast(t.bg, t.surface);
            assert!(row > 1.15, "{}: nobody sees which row is chosen, {row}", t.name);
        }
        // The first two are the plain ones, and each is there in both ways.
        assert_eq!((all[0].name.as_str(), all[1].name.as_str(), all.len()), ("gruvbox", "gruvbox-light", 18));
        assert!(all.chunks(2).all(|p| p[1].name == format!("{}{LIGHT}", p[0].name)));
        // What there is to choose instead.
        let [_, light, nord, ..] = all.as_slice() else { panic!() };
        let new = [Theme { good: 0x767006, warn: 0x996101, ..light.clone() }, Theme { error: 0xe17f87, ..nord.clone() }];
        assert!(new.iter().all(|t| t.unreadable(&OURS).is_empty()));
    }

    #[test]
    fn each_pair_has_one_that_follows_the_desktop() {
        let own = |name: &str, light| Theme { name: name.into(), light, bg: 7, ..Theme::default() };
        let start = || {
            let mut all = Theme::built_in();
            all.extend([own("sea", false), own("sea-light", true), own("sun-light", true), own("odd", true), own("odd-light", true)]);
            all.extend([own("my", false), own("my-light", true), own("my-auto", false)]);
            all
        };
        let with = |around: &Around| {
            let mut all = start();
            following(&mut all, around);
            all
        };
        let get = |all: &[Theme], name: &str| all.iter().find(|t| t.name == name).unwrap_or_else(|| panic!("{name}")).clone();
        let (dark, light) = (with(&Around::default()), with(&Around { light: true, known: true, wallpaper: None }));
        let count = |all: &[Theme]| all.iter().filter(|t| t.follows.desktop).count();
        assert_eq!((count(&dark), dark.len()), (11, start().len() + 13), "nine of ours, one of the user's and the wallpaper");
        for (all, bg) in [(&dark, 0x2e3440), (&light, 0xeceff4)] {
            let t = get(all, "nord-auto");
            assert_eq!(
                (t.bg, t.light, t.follows),
                (bg, bg == 0xeceff4, Follows { desktop: true, wallpaper: false, guess: bg == 0x2e3440 })
            );
        }
        // One without its other half has none, and one of the user's stays as it is.
        assert!(!dark.iter().any(|t| ["sun-auto", "odd-auto"].contains(&t.name.as_str())));
        assert_eq!(get(&light, "my-auto"), own("my-auto", false));
        let names = names(&dark);
        assert!(names.starts_with("gruvbox, nord, rose-pine, ") && names.contains("mono, sea, sun-light, odd, odd-light, my, "), "{names}");
        // Those that follow nothing are the same as before, in the same order.
        assert!(dark.iter().filter(|t| t.follows == Follows::default()).eq(start().iter()));
    }

    #[test]
    fn the_colours_of_the_wallpaper() {
        let made = |bg, light| Theme { bg, light, ..Theme::default() };
        let mut around = Around { light: true, known: true, wallpaper: Some(Box::new([made(1, false), made(2, true)])) };
        let get = |around: &Around, name: &str| {
            let mut all = Theme::built_in();
            following(&mut all, around);
            all.into_iter().find(|t| t.name == name).unwrap()
        };
        let of = |around: &Around, name| (get(around, name).bg, get(around, name).light, get(around, name).follows.desktop);
        assert_eq!([of(&around, "wallpaper"), of(&around, "wallpaper-light")], [(1, false, false), (2, true, false)]);
        assert_eq!(of(&around, "wallpaper-auto"), (2, true, true));
        around.light = false;
        assert_eq!(of(&around, "wallpaper-auto"), (1, false, true));
        assert!(get(&around, "wallpaper-auto").follows.wallpaper);
        // Until there is one: the plain colours.
        assert_eq!(get(&Around::default(), "wallpaper").bg, Theme::default().bg);
        // What the wallpaper process gets and saves knows nothing of it.
        assert!(!serde_json::to_string(&get(&around, "wallpaper-auto")).unwrap().contains("follows"));
    }
}
