//! Reads the user's photos.
use image::{DynamicImage, ImageError, ImageDecoder, ImageReader, Limits, imageops::FilterType};
use crate::{Photo, Renderer, Shader, why};
use std::fs::File;
use std::io::{BufReader, ErrorKind::UnexpectedEof};
use std::path::{Path, PathBuf};

/// The photo a shader is to show: named after "photo:", or chosen beside it.
pub fn chosen(shader: &str, photo: Option<&Path>) -> Option<PathBuf> {
    shader.strip_prefix("photo:").map(PathBuf::from).or(photo.map(PathBuf::from))
}

/// Brings the photo to the graphics card, if the shader shows one. `longest` in pixels is as good as it has to be.
pub fn load_for(r: &Renderer, shader: &Shader, photo: Option<&Path>, longest: u32) -> Result<Option<Photo>, String> {
    if !shader.uses_photo {
        return Ok(None);
    }
    match photo {
        Some(path) => load(path, longest.clamp(2048, r.max_size().min(8192))).and_then(|p| r.photo(&p.rgba, p.size)).map(Some),
        None if shader.header.needs_photo => Err(format!("“{}” needs a picture: photo:/path/to/picture.jpg", shader.name)),
        None => Ok(None),
    }
}

/// Pixels as RGBA, top row first.
pub struct Pixels {
    pub rgba: Vec<u8>,
    pub size: (u32, u32),
}

/// JPEG, PNG or WebP, turned the way the camera was held, and no longer than `longest` on either side.
pub fn load(path: &Path, longest: u32) -> Result<Pixels, String> {
    let fail = |why: String| format!("Can't show {}: {why}", path.display());
    if !std::fs::metadata(path).map_err(|e| fail(why(&e)))?.is_file() {
        return Err(fail("it isn't a file".into()));
    }
    // By what is in it: its name may be wrong.
    let reader = File::open(path).and_then(|f| ImageReader::new(BufReader::new(f)).with_guessed_format());
    let mut reader = reader.map_err(|e| fail(why(&e)))?;
    if reader.format().is_none() {
        return Err(fail("it isn't a JPEG, PNG or WebP picture".into()));
    }
    // A small file can claim to be a huge picture.
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(20_000), Some(20_000), Some(1 << 30));
    reader.limits(limits);
    let read = || -> image::ImageResult<DynamicImage> {
        let mut decoder = reader.into_decoder()?;
        let turned = decoder.orientation()?;
        let mut picture = DynamicImage::from_decoder(decoder)?;
        picture.apply_orientation(turned);
        Ok(picture)
    };
    let mut picture = read().map_err(|e| {
        fail(match e {
            ImageError::Limits(_) => "this picture is too big".into(),
            ImageError::Decoding(_) => "this picture is damaged".into(),
            ImageError::IoError(e) if e.kind() == UnexpectedEof => "this picture is damaged".into(),
            ImageError::IoError(e) => why(&e),
            other => other.to_string(),
        })
    })?;
    if picture.width().max(picture.height()) > longest {
        picture = picture.resize(longest, longest, FilterType::Triangle);
    }
    let mut picture = picture.into_rgba8();
    // Shaders expect colour multiplied by alpha.
    for p in picture.pixels_mut().filter(|p| p.0[3] != 255) {
        let a = p.0[3] as u32;
        p.0[..3].iter_mut().for_each(|c| *c = ((*c as u32 * a + 127) / 255) as u8);
    }
    let size = picture.dimensions();
    Ok(Pixels { rgba: picture.into_raw(), size })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_why_it_cant_show_a_file() {
        let dir = std::env::temp_dir().join(format!("photo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let why = |name: &str| {
            let e = load(&dir.join(name), 100).err().unwrap();
            e.strip_prefix(&format!("Can't show {}: ", dir.join(name).display())).expect(&e).to_string()
        };
        std::fs::write(dir.join("text.png"), "not a picture").unwrap();
        std::fs::write(dir.join("half.png"), b"\x89PNG\r\n\x1a\n\0\0").unwrap();
        assert_eq!(why("nope.png"), "this file doesn't exist");
        assert_eq!((why("").as_str(), why("text.png").as_str()), ("it isn't a file", "it isn't a JPEG, PNG or WebP picture"));
        assert_eq!(why("half.png"), "this picture is damaged");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
