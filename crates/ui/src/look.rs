//! The colours and fonts of the mockup, made from the theme in the settings.
use gpui_kit::component::{Theme, ThemeMode, input::CursorBlink};
use gpui_kit::{App, AssetSource, Global, Hsla, Pixels, SharedString, rgb, transparent_black};
use launcher_core::{Tone, config::Config};
use std::borrow::Cow;
use std::cell::RefCell;

const SANS: &str = "Fira Sans";
const MONO: &str = "Fira Mono";

/// What the settings say about letters. Only for the window's thread, which alone draws.
#[derive(Clone, PartialEq)]
struct Letters {
    sans: SharedString,
    mono: SharedString,
    zoom: f32,
}

thread_local! {
    static LETTERS: RefCell<Letters> = const { RefCell::new(Letters { sans: SharedString::new_static(SANS), mono: SharedString::new_static(MONO), zoom: 1. }) };
    /// Fonts that were missing, to say so only once.
    static MISSING: RefCell<Vec<String>> = const { RefCell::new(vec![]) };
}

/// The font for names and texts, and the one for the prompt, the log and code.
pub fn sans() -> SharedString {
    LETTERS.with_borrow(|l| l.sans.clone())
}
pub fn mono() -> SharedString {
    LETTERS.with_borrow(|l| l.mono.clone())
}
/// How much larger everything is than in the mockup. Not only the letters: what is around them grows too, so that every layout holds.
pub fn zoom() -> f32 {
    LETTERS.with_borrow(|l| l.zoom)
}
/// A length of the mockup in the window. What comes from the window or a screen is in `gpui_kit::px` already.
pub fn px(length: f32) -> Pixels {
    gpui_kit::px(length * zoom())
}

/// The family with this name, whatever its capital letters, or ours when there is none.
fn family(wanted: &str, ours: &'static str, cx: &App) -> SharedString {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return ours.into();
    }
    if let Some(name) = same(wanted, cx.text_system().all_font_names()) {
        return name.into();
    }
    let new = MISSING.with_borrow_mut(|m| (!m.iter().any(|m| m == wanted)).then(|| m.push(wanted.into())).is_some());
    if new {
        launcher_core::complain(format!("there is no font “{wanted}”, so {ours} takes its place"));
    }
    ours.into()
}

fn same(wanted: &str, all: Vec<String>) -> Option<String> {
    all.into_iter().find(|name| name.to_lowercase() == wanted.to_lowercase())
}

#[derive(Clone, Copy, Default)]
pub struct Look {
    pub bg: Hsla,
    /// The background of the panel, which lets some of the desktop through.
    pub glass: Hsla,
    /// The same for a question of the launcher, such as one for permission. It can be read whatever is behind the window: `solidity`.
    pub solid: Hsla,
    pub surface: Hsla,
    pub fg: Hsla,
    pub dim: Hsla,
    pub accent: Hsla,
    pub border: Hsla,
    pub line: Hsla,
    pub hover: Hsla,
    good: Hsla,
    warn: Hsla,
    error: Hsla,
    info: Hsla,
}
impl Global for Look {}

impl Look {
    pub fn of(cx: &App) -> Look {
        *cx.global::<Look>()
    }
    pub fn tone(&self, tone: Tone) -> Hsla {
        match tone {
            Tone::Normal => self.fg,
            Tone::Dim => self.dim,
            Tone::Accent => self.accent,
            Tone::Good => self.good,
            Tone::Warn => self.warn,
            Tone::Error => self.error,
            Tone::Info => self.info,
        }
    }
}

pub fn fonts(cx: &App) {
    let fonts: [&'static [u8]; 5] = [
        include_bytes!("../fonts/FiraSans-Regular.otf"),
        include_bytes!("../fonts/FiraSans-Medium.otf"),
        include_bytes!("../fonts/FiraSans-SemiBold.otf"),
        include_bytes!("../fonts/FiraMono-Regular.otf"),
        include_bytes!("../fonts/FiraMono-Medium.otf"),
    ];
    if let Err(e) = cx.text_system().add_fonts(fonts.map(Cow::Borrowed).into()) {
        launcher_core::complain(format!("fonts: {e:#}"));
    }
}

fn glass(config: &Config) -> f32 {
    if config.glass.is_finite() { config.glass.clamp(0., 1.) } else { 0. }
}
/// How solid the background of a question is: as the user wants it, but never less than its text needs over the brightest and the darkest window.
fn solidity(config: &Config) -> f32 {
    (1. - glass(config)).max(config.theme.solid())
}

/// True when the letters are others than before.
pub fn apply(config: &Config, cx: &mut App) -> bool {
    let font = &config.font;
    let zoom = if font.size.is_finite() { font.size.clamp(0.8, 1.5) } else { 1. };
    let letters = Letters { sans: family(&font.sans, SANS, cx), mono: family(&font.mono, MONO, cx), zoom };
    let changed = LETTERS.with_borrow_mut(|l| std::mem::replace(l, letters.clone()) != letters);
    let t = &config.theme;
    let color = |v: u32| -> Hsla { rgb(v).into() };
    let (bg, fg) = (color(t.bg), color(t.fg));
    let look = Look {
        bg,
        glass: bg.opacity(1. - glass(config)),
        solid: bg.opacity(solidity(config)),
        surface: color(t.surface),
        fg,
        dim: color(t.dim),
        accent: color(t.accent),
        border: fg.opacity(0.16),
        line: fg.opacity(0.12),
        hover: fg.opacity(0.10),
        good: color(t.good),
        warn: color(t.warn),
        error: color(t.error),
        info: color(t.info),
    };
    cx.set_global(look);
    // The same for the ready-made parts of the Kit.
    Theme::change(if t.light { ThemeMode::Light } else { ThemeMode::Dark }, None, cx);
    Theme::update(cx, |theme| {
        let c = &mut theme.colors;
        c.background = transparent_black();
        c.foreground = look.fg;
        c.muted_foreground = look.dim;
        c.secondary = look.surface;
        c.border = look.line;
        c.popover = look.bg;
        c.popover_foreground = look.fg;
        c.accent = look.surface;
        c.accent_foreground = look.fg;
        c.caret = look.accent;
        c.primary = look.accent;
        c.primary_foreground = look.bg;
        c.selection = look.accent.opacity(0.3);
        c.scrollbar = transparent_black();
        c.scrollbar_thumb = look.surface;
        theme.tokens = (&theme.colors).into();
        theme.font_family = sans();
        theme.mono_font_family = mono();
        theme.font_size = px(15.);
        // Steady: a blinking caret redraws the window for as long as it is open.
        theme.cursor_blink = CursorBlink::steady();
    });
    cx.refresh_windows();
    changed
}

/// Our own line icons, then those of the Kit.
pub struct Assets;

const ICONS: [(&str, &[u8]); 15] = [
    ("app", include_bytes!("icons/app.svg")),
    ("back", include_bytes!("icons/back.svg")),
    ("bell", include_bytes!("icons/bell.svg")),
    ("calendar", include_bytes!("icons/calendar.svg")),
    ("check", include_bytes!("icons/check.svg")),
    ("close", include_bytes!("icons/close.svg")),
    ("command", include_bytes!("icons/command.svg")),
    ("copy", include_bytes!("icons/copy.svg")),
    ("file", include_bytes!("icons/file.svg")),
    ("history", include_bytes!("icons/history.svg")),
    ("plugin", include_bytes!("icons/plugin.svg")),
    ("search", include_bytes!("icons/search.svg")),
    ("sum", include_bytes!("icons/sum.svg")),
    ("terminal", include_bytes!("icons/terminal.svg")),
    ("window", include_bytes!("icons/window.svg")),
];

/// The path of a built-in icon. A plain one for a name that doesn't exist.
pub fn icon(name: &str) -> SharedString {
    let known = ICONS.iter().any(|(n, _)| *n == name);
    format!("ours/{}", if known { name } else { "app" }).into()
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        match path.strip_prefix("ours/") {
            Some(name) => Ok(ICONS.iter().find(|(n, _)| *n == name).map(|(_, bytes)| Cow::Borrowed(*bytes))),
            None => gpui_kit::assets::Assets.load(path),
        }
    }
    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

#[cfg(test)]
mod tests {
    use super::{same, solidity};
    use launcher_core::config::Config;

    #[test]
    fn a_question_is_solid_whatever_the_glass() {
        let with = |glass: f32| solidity(&Config { glass, ..Config::default() });
        assert_eq!(with(0.), 1.);
        assert!(with(1.) > 0.5 && with(1.) == Config::default().theme.solid() && with(f32::NAN) == 1.);
    }

    #[test]
    fn a_font_is_found_by_its_name() {
        let all = || ["DejaVu Sans", "DejaVu Sans Mono"].map(String::from).to_vec();
        assert_eq!(same("dejavu sans mono", all()).as_deref(), Some("DejaVu Sans Mono"));
        assert_eq!(same("DejaVu", all()), None, "half a name is none");
    }
}
