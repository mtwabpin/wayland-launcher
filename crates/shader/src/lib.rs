//! GLSL shaders without a window: the gallery, their settings, compiling, drawing, images. No Wayland and no GPUI.
//! Everything that draws runs in the `launcher-wallpaper` program, so that a crash in the graphics driver can't take the launcher down.

// In the launcher: search results, commands and the page. `launcher-wallpaper` takes only `provider::Monitor` from here.
mod page;
pub mod provider;

// What draws. It runs only in `launcher-wallpaper`, also when the launcher starts that for a preview or small pictures. The window gets only
// `dmabuf::Buffer`.
pub mod check;
mod complete;
pub mod dmabuf;
pub mod egl;
pub mod export;
pub mod guard;
mod preprocess;
pub mod renderer;

// Both use these: where shaders come from, what their text says, what was chosen, and how the two programs talk to each other.
pub mod agsl;
pub mod client;
pub mod colours;
pub mod follow;
pub mod gallery;
pub mod header;
pub mod photo;
pub mod preview;
pub mod saved;
pub mod thumbs;
pub mod tokens;

pub use export::{Order, Studio};
pub use follow::Follow;
pub use gallery::{Gallery, Source};
pub use header::{Header, Param};
pub use preview::{Preview, Scene, Shot};
pub use provider::{ID, Shaders};
pub use renderer::{Canvas, Frame, Part, Photo, Pointer, Renderer, Shader};
pub use saved::{Choice, Saved, Shown, Trying};

use launcher_core::theme::Theme;
use std::collections::BTreeMap;

/// Where the clock of a shader starts, in seconds. At 0 many scenes are still empty.
pub const START: f64 = 14.0;

/// A theme as shaders see it: red, green, blue and alpha from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// In the order of `Theme::COLOURS`.
    pub colors: [[f32; 4]; 9],
    pub dark: f32,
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

/// Works with a file that anybody may have written. A mistake in our own code becomes an error of that file, and doesn't end the thread.
pub fn careful<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
    done.unwrap_or_else(|_| Err("The launcher made a mistake with this file. Its log says more.".into()))
}

/// Why something can't be done with a file, in words for people.
pub fn why(e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        NotFound => "this file doesn't exist".into(),
        PermissionDenied => "this isn't allowed".into(),
        StorageFull => "the disk is full".into(),
        // Without " (os error 5)".
        _ => e.to_string().split(" (os error").next().unwrap().into(),
    }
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

/// Settings the way people type them: speed=0.5, fit=whole. The header knows the names and choices.
pub fn settings<S: AsRef<str>>(header: &Header, pairs: &[S]) -> Result<BTreeMap<String, f32>, String> {
    let one = |pair: &str| {
        let (name, value) = pair.split_once('=').ok_or_else(|| format!("A setting looks like speed=0.5, not “{pair}”"))?;
        let Some(p) = header.params.iter().find(|p| p.id == name) else {
            let names: Vec<&str> = header.params.iter().map(|p| p.id.as_str()).collect();
            let has = if names.is_empty() { "it has no settings".into() } else { format!("it has {}", names.join(", ")) };
            return Err(format!("This shader has no setting “{name}”, {has}"));
        };
        Ok((name.to_string(), p.read(value)?))
    };
    pairs.iter().map(|p| one(p.as_ref())).collect()
}

/// "3840x2160"
pub fn size(text: &str) -> Result<(u32, u32), String> {
    let (w, h) = text
        .split_once('x')
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .ok_or_else(|| format!("A size looks like 3840x2160, not “{text}”"))?;
    if w == 0 || h == 0 || w > 16384 || h > 16384 { Err(format!("{text}: each side can be 1 to 16384 pixels")) } else { Ok((w, h)) }
}
