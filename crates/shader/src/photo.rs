//! Reads the user's photos.
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, imageops::FilterType};
use std::path::Path;

/// Pixels as RGBA, top row first.
pub struct Pixels {
    pub rgba: Vec<u8>,
    pub size: (u32, u32),
}

/// JPEG, PNG or WebP, turned the way the camera was held, and no longer than `longest` on either side.
pub fn load(path: &Path, longest: u32) -> Result<Pixels, String> {
    let fail = |why: String| format!("can't show {}: {why}", path.display());
    if !std::fs::metadata(path).map_err(|e| fail(e.to_string()))?.is_file() {
        return Err(fail("it isn't a file".into()));
    }
    let mut reader = ImageReader::open(path).and_then(ImageReader::with_guessed_format).map_err(|e| fail(e.to_string()))?;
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
    let mut picture = read().map_err(|e| fail(e.to_string()))?;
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
