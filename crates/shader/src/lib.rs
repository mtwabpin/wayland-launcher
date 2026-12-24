//! GLSL shaders without a window: the gallery, their settings, compiling, drawing, images. No Wayland and no GPUI.
//! Everything that draws runs in the `launcher-wallpaper` program, so that a crash in the graphics driver can't take the launcher down.
pub mod client;
pub mod egl;
pub mod export;
pub mod gallery;
pub mod guard;
pub mod header;
pub mod photo;
pub mod renderer;
pub mod saved;
pub mod tokens;

pub use export::{Order, Studio};
pub use gallery::{Gallery, Source};
pub use header::{Header, Param};
pub use renderer::{Canvas, Frame, Part, Photo, Renderer, Shader};
pub use saved::{Choice, Saved};

use launcher_core::theme::Theme;

/// Where the clock of a shader starts, in seconds. At 0 many scenes are still empty.
pub const START: f64 = 14.0;

/// A theme as shaders see it: red, green, blue and alpha from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub colors: [[f32; 4]; 9],
    pub dark: f32,
}

impl Look {
    pub const NAMES: [&'static str; 9] = ["bg", "surface", "fg", "dim", "accent", "good", "warn", "error", "info"];
}

impl From<&Theme> for Look {
    fn from(t: &Theme) -> Look {
        let colors = [t.bg, t.surface, t.fg, t.dim, t.accent, t.good, t.warn, t.error, t.info];
        Look { colors: colors.map(rgba), dark: if t.light { 0.0 } else { 1.0 } }
    }
}

fn rgba(c: u32) -> [f32; 4] {
    let part = |shift: u32| (c >> shift & 255) as f32 / 255.0;
    [part(16), part(8), part(0), 1.0]
}

/// The local date for `date` in shaders: year, month from 1, day, seconds since midnight. `hour` replaces the time of day.
pub fn date(hour: Option<f32>) -> [f32; 4] {
    // SAFETY: both calls only write to `tm`.
    let tm = unsafe {
        let (mut tm, now) = (std::mem::zeroed(), libc::time(std::ptr::null_mut()));
        libc::localtime_r(&now, &mut tm);
        tm
    };
    let seconds = hour.map_or((tm.tm_hour * 3600 + tm.tm_min * 60 + tm.tm_sec) as f32, |h| h * 3600.0);
    [tm.tm_year as f32 + 1900.0, tm.tm_mon as f32 + 1.0, tm.tm_mday as f32, seconds]
}

/// "3840x2160"
pub fn size(text: &str) -> Result<(u32, u32), String> {
    let (w, h) = text.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))).ok_or_else(|| format!("a size looks like 3840x2160, not “{text}”"))?;
    if w == 0 || h == 0 || w > 16384 || h > 16384 { Err(format!("{text}: each side can be 1 to 16384 pixels")) } else { Ok((w, h)) }
}
