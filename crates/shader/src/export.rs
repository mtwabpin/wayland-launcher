//! Pictures from shaders, with no window and no compositor: images as files, thumbnails.
use crate::egl::{Egl, Target};
use crate::{Canvas, Frame, Gallery, Look, Part, Photo, Renderer, START, Shader, date, photo};
use png::{BitDepth, ColorType, DeflateCompression, Filter};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The longest single job for the graphics card. Other programs, the compositor too, wait while one runs.
const JOB: Duration = Duration::from_millis(8);
/// Pixels drawn and read back at a time, so that a big image needs little memory.
const BAND: u32 = 2_000_000;

/// What to draw.
#[derive(Clone, Debug)]
pub struct Order {
    /// As for `Gallery::find`.
    pub shader: String,
    pub size: (u32, u32),
    pub params: BTreeMap<String, f32>,
    pub values: BTreeMap<String, f32>,
    pub photo: Option<PathBuf>,
    pub look: Look,
    /// The moment of the animation in seconds. None: the best one, if the shader names it.
    pub at: Option<f64>,
    /// The time of day, 0 to 24. None: now.
    pub hour: Option<f32>,
    /// Keep the shader's own alpha instead of putting the theme's background behind it.
    pub transparent: bool,
}

/// Draws without a window. One context for many pictures: making one takes 70 ms.
pub struct Studio {
    pub egl: Egl,
    pub renderer: Renderer,
}

impl Studio {
    pub fn new() -> Result<Studio, String> {
        let egl = Egl::new(Target::Surfaceless)?;
        let renderer = Renderer::new(egl.gl())?;
        Ok(Studio { egl, renderer })
    }

    /// Compiles what an order needs.
    pub fn prepare(&self, gallery: &Gallery, order: &Order) -> Result<(Shader, Option<Photo>), String> {
        let r = &self.renderer;
        let shader = r.compile(&gallery.find(&order.shader)?)?;
        let path = order.shader.strip_prefix("photo:").map(PathBuf::from).or(order.photo.clone());
        let photo = match path.filter(|_| shader.uses_photo) {
            Some(p) => Some(photo::load(&p, r.max_size().min(8192)).and_then(|p| r.photo(&p.rgba, p.size))),
            None => None,
        };
        match photo.transpose() {
            Ok(photo) => Ok((shader, photo)),
            Err(e) => {
                r.delete(shader);
                Err(e)
            }
        }
    }

    /// Draws one picture from top to bottom and hands over RGBA rows, colour multiplied by alpha, a band at a time.
    pub fn draw(&self, order: &Order, shader: &Shader, photo: Option<&Photo>, mut rows: impl FnMut(Vec<u8>) -> Result<(), String>) -> Result<(), String> {
        let r = &self.renderer;
        let (width, height) = order.size;
        let time = order.at.or(shader.header.still).unwrap_or(START);
        let frame = Frame {
            width, height, time, date: date(order.hour), scale: 1.0, look: &order.look, params: &order.params, values: &order.values, photo,
        };
        r.cost(shader, &frame)?;
        let band = (BAND / width).clamp(1, height);
        let canvas = Canvas::new(r, width, band)?;
        let mut draw = || {
            // Grow or shrink the strips so that each job takes about the same short time.
            let (mut top, mut step) = (height, 16);
            while top > 0 {
                let part = Part { x: 0, y: top.saturating_sub(band), width, height: band.min(top) };
                canvas.bind(r);
                r.begin(shader, &frame, part, order.transparent);
                let mut y = 0;
                while y < part.height {
                    let (start, n) = (Instant::now(), step.min(part.height - y));
                    r.rows(part, y, n);
                    if !r.finish(Duration::from_secs(8)) || self.egl.lost() {
                        return Err(format!("{} took too long, or the graphics card was reset", shader.name));
                    }
                    let fit = n as f64 * JOB.as_secs_f64() / start.elapsed().as_secs_f64();
                    step = (fit as u32).clamp((n / 2).max(1), n * 2);
                    y += n;
                }
                rows(canvas.read(r, part.height))?;
                top = part.y;
            }
            Ok(())
        };
        let result = draw();
        canvas.delete(r);
        result
    }

    /// Draws a picture into a PNG file. The file appears only when it is complete.
    pub fn export(&self, gallery: &Gallery, order: &Order, out: &Path) -> Result<(), String> {
        let (shader, photo) = self.prepare(gallery, order)?;
        let result = write_png(out, order.size, order.transparent, |png| {
            self.draw(order, &shader, photo.as_ref(), |rows| png.write_all(&for_png(rows, order.transparent)).map_err(|e| e.to_string()))
        });
        self.renderer.delete(shader);
        photo.into_iter().for_each(|p| self.renderer.delete_photo(p));
        result
    }
}

/// PNG keeps colour and alpha apart.
fn for_png(mut rows: Vec<u8>, alpha: bool) -> Vec<u8> {
    if !alpha {
        let mut to = 0;
        for from in (0..rows.len()).step_by(4) {
            rows.copy_within(from..from + 3, to);
            to += 3;
        }
        rows.truncate(to);
        return rows;
    }
    for p in rows.chunks_exact_mut(4).filter(|p| p[3] != 255) {
        let a = p[3] as u32;
        p[..3].iter_mut().for_each(|c| *c = if a == 0 { 0 } else { ((*c as u32 * 255 + a / 2) / a).min(255) as u8 });
    }
    rows
}

fn write_png(path: &Path, size: (u32, u32), alpha: bool, fill: impl FnOnce(&mut dyn Write) -> Result<(), String>) -> Result<(), String> {
    let fail = |e: &dyn std::fmt::Display| format!("can't write {}: {e}", path.display());
    let mut part = path.as_os_str().to_owned();
    part.push(format!(".{}.part", std::process::id()));
    let part = PathBuf::from(part);
    let write = || -> Result<(), String> {
        let file = std::fs::File::create(&part).map_err(|e| fail(&e))?;
        let mut e = png::Encoder::new(std::io::BufWriter::new(file), size.0, size.1);
        e.set_color(if alpha { ColorType::Rgba } else { ColorType::Rgb });
        e.set_depth(BitDepth::Eight);
        e.set_deflate_compression(DeflateCompression::Level(1));
        e.set_filter(Filter::Paeth);
        e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        let mut png = e.write_header().and_then(|w| w.into_stream_writer_with_size(1 << 18)).map_err(|e| fail(&e))?;
        fill(&mut png)?;
        png.finish().map_err(|e| fail(&e))?;
        std::fs::rename(&part, path).map_err(|e| fail(&e))
    };
    let result = write();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}
