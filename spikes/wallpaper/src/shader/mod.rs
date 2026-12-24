//! The GLSL renderer, with no Wayland code: header parsing, uniforms, compiling, drawing and reading back.
//! The wallpaper, the image export and (later) live cards in the UI all use this module.

pub mod egl;
pub mod header;
pub mod host;
pub mod renderer;

pub use header::Header;
pub use host::{Frame, Theme};
pub use renderer::{Offscreen, Renderer, Shader, Strip};

/// The 13 shaders of the mockup, extracted by `extract.py`. MIT licence, see `shaders/LICENSE`.
macro_rules! gallery {
    ($($name:literal)*) => { pub const GALLERY: &[(&str, &str)] = &[$(($name, include_str!(concat!("../../shaders/", $name, ".frag")))),*]; };
}
gallery! { "mountains" "pond" "koi" "dunes" "lanterns" "black-hole" "jellyfish" "earth" "rain-valley" "windows" "contour" "humpback" "rain" }

/// Finds a shader by gallery name, as `color:#rrggbb`, or as a path to a file. Returns its name and source.
pub fn load(spec: &str) -> Result<(String, String), String> {
    if let Some((name, src)) = GALLERY.iter().find(|(n, _)| *n == spec) {
        return Ok((name.to_string(), src.to_string()));
    }
    if let Some(hex) = spec.strip_prefix("color:") {
        let [r, g, b, _] = host::hex(hex).ok_or(format!("{hex} is not a color like #1d2021"))?;
        return Ok((spec.into(), format!("void mainImage(out vec4 color, in vec2 p) {{ color = vec4({r:?}, {g:?}, {b:?}, 1.0); }}\n")));
    }
    let src = std::fs::read_to_string(spec).map_err(|e| format!("{spec} is neither a gallery shader nor a readable file: {e}"))?;
    Ok((spec.rsplit('/').next().unwrap_or(spec).into(), src))
}
