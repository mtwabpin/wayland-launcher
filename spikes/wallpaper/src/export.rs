//! One shader to a PNG, with no window and no compositor.

use crate::args::{self, Args};
use crate::shader::{self, Frame, Offscreen, Renderer, Strip, Theme, egl, host};
use glow::HasContext;
use std::time::{Duration, Instant};

pub fn run(mut a: Args) -> Result<(), String> {
    let (w, h) = args::size(&a.text("--size")?.unwrap_or("1920x1080".into()))?;
    let at = a.number("--at", 0.0, 1e9)?.unwrap_or(14.0);
    let hour = a.number("--hour", 0.0, 24.0)?.map(|h| h as f32);
    let out = a.text("-o")?.ok_or("export needs -o FILE.png")?;
    let theme = Theme::named(&a.text("--theme")?.unwrap_or("gruvbox".into()))?;
    let transparent = a.flag("--transparent");
    let whole = a.flag("--no-strips");
    let budget = a.number("--job-ms", 0.5, 1000.0)?.unwrap_or(8.0);
    let small = a.flag("--small");
    let params = args::params(&mut a)?;
    let spec = a.word().ok_or("export needs a shader")?;
    a.finish()?;

    let start = Instant::now();
    let (name, source) = shader::load(&spec)?;
    let egl = egl::Egl::new(egl::Target::Surfaceless, true)?;
    let mut r = Renderer::new(egl.gl())?;
    let setup = start.elapsed();
    let s = r.compile(&name, &source)?;
    let picture = Offscreen::new(&r, w, h)?;
    let frame = Frame { width: w, height: h, time: at, date: host::date(hour), theme, params: &params };

    let start = Instant::now();
    let (mut jobs, mut longest) = (0, Duration::ZERO);
    if whole {
        r.draw(&s, &frame, None, transparent);
        unsafe { r.gl.finish() };
        (jobs, longest) = (1, start.elapsed());
    } else {
        // Grow or shrink the strips so each job takes about the same short time. A long job blocks the
        // compositor and every other program on this GPU until it is finished.
        let (mut y, mut rows) = (0, 16.min(h));
        while y < h {
            let t = Instant::now();
            r.draw(&s, &frame, Some(Strip { y, rows }), transparent);
            unsafe { r.gl.finish() };
            let took = t.elapsed();
            (y, jobs, longest) = (y + rows, jobs + 1, longest.max(took));
            let fit = (rows as f64 * budget / (took.as_secs_f64() * 1000.0)) as u32;
            rows = fit.clamp((rows / 2).max(4), rows * 2).min(h - y);
        }
    }
    let draw = start.elapsed();

    let start = Instant::now();
    let mut pixels = picture.read(&r);
    let read = start.elapsed();

    let start = Instant::now();
    if transparent {
        // PNG keeps color and alpha apart, shaders return them multiplied.
        for p in pixels.chunks_exact_mut(4).filter(|p| p[3] != 255) {
            let a = p[3] as u32;
            for c in &mut p[..3] {
                *c = if a == 0 { 0 } else { ((*c as u32 * 255 + a / 2) / a).min(255) as u8 };
            }
        }
    } else {
        // Drawn over the theme's background, so alpha is always full and needn't be stored.
        pixels = pixels.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    }
    let bytes = write_png(&out, w, h, &pixels, transparent, small)?;
    let encode = start.elapsed();

    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    println!(
        "{name} {w}x{h} at {at} s: set-up {:.0} ms, compile {:.0} ms, GPU {:.0} ms in {jobs} jobs (longest {:.1} ms), readback {:.0} ms, PNG {:.0} ms, {:.1} MB -> {out}",
        ms(setup), ms(s.compile_time), ms(draw), ms(longest), ms(read), ms(encode), bytes as f64 / 1e6
    );
    Ok(())
}

fn write_png(path: &str, w: u32, h: u32, pixels: &[u8], alpha: bool, small: bool) -> Result<u64, String> {
    let fail = |e: &dyn std::fmt::Display| format!("can't write {path}: {e}");
    // Write next to the target and rename, so a full disk or a crash never leaves half a picture there.
    let part = format!("{path}.part");
    let file = std::fs::File::create(&part).map_err(|e| fail(&e))?;
    let mut e = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    e.set_color(if alpha { png::ColorType::Rgba } else { png::ColorType::Rgb });
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(if small { png::Compression::Balanced } else { png::Compression::Fast });
    e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut writer = e.write_header().map_err(|e| fail(&e))?;
    writer.write_image_data(pixels).map_err(|e| fail(&e))?;
    writer.finish().map_err(|e| fail(&e))?;
    std::fs::rename(&part, path).map_err(|e| fail(&e))?;
    std::fs::metadata(path).map(|m| m.len()).map_err(|e| fail(&e))
}
