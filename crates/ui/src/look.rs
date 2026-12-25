//! The colours and fonts of the mockup, made from the theme in the settings.
use gpui_kit::component::{Theme, ThemeMode, input::CursorBlink};
use gpui_kit::{App, AssetSource, Global, Hsla, SharedString, px, rgb, transparent_black};
use launcher_core::{Tone, config::Config};
use std::borrow::Cow;

pub const SANS: &str = "Fira Sans";
pub const MONO: &str = "Fira Mono";

#[derive(Clone, Copy, Default)]
pub struct Look {
    pub bg: Hsla,
    /// The background of the panel, which lets some of the desktop through.
    pub glass: Hsla,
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

pub fn apply(config: &Config, cx: &mut App) {
    let t = &config.theme;
    let color = |v: u32| -> Hsla { rgb(v).into() };
    let (bg, fg) = (color(t.bg), color(t.fg));
    let look = Look {
        bg,
        glass: bg.opacity(1. - config.glass.clamp(0., 1.)),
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
        c.selection = look.accent.opacity(0.3);
        c.scrollbar = transparent_black();
        c.scrollbar_thumb = look.surface;
        theme.tokens = (&theme.colors).into();
        theme.font_family = SANS.into();
        theme.mono_font_family = MONO.into();
        theme.font_size = px(15.);
        // Steady: a blinking caret redraws the window for as long as it is open.
        theme.cursor_blink = CursorBlink::steady();
    });
    cx.refresh_windows();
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
