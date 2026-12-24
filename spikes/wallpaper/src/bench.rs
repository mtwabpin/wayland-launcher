//! GPU time of one frame, without a window: `bench [--size 1920x1080] [--frames 120] [shader...]`.

use crate::args::{self, Args};
use crate::shader::{self, Frame, GALLERY, Offscreen, Renderer, Theme, egl, host};
use crate::stats::{chip, percentile, sorted};
use glow::HasContext;
use std::time::{Duration, Instant};

pub fn run(mut a: Args) -> Result<(), String> {
    let (w, h) = args::size(&a.text("--size")?.unwrap_or("1920x1080".into()))?;
    let frames = a.number("--frames", 1.0, 1e6)?.unwrap_or(120.0) as usize;
    let hour = a.number("--hour", 0.0, 24.0)?.map(|h| h as f32);
    // Print every frame's time instead of a summary, to see how the first ones differ.
    let each = a.flag("--each");
    let mut names = vec![];
    while let Some(n) = a.word() {
        names.push(n);
    }
    a.finish()?;
    if names.is_empty() {
        names = GALLERY.iter().map(|(n, _)| n.to_string()).collect();
    }
    let egl = egl::Egl::new(egl::Target::Surfaceless, true)?;
    let mut r = Renderer::new(egl.gl())?;
    if !r.has_gpu_timer() {
        return Err("the driver has no GL_EXT_disjoint_timer_query".into());
    }
    let picture = Offscreen::new(&r, w, h)?;
    if !each {
        println!("{:<12} {:>4} {:>8} | {:>7} {:>7} {:>7} {:>7} | {:>7} | {:>5}", "shader", "@fps", "compile", "first", "median", "p95", "max", "wall", "MHz");
    }
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    for spec in names {
        let (name, source) = shader::load(&spec)?;
        let s = r.compile(&name, &source)?;
        let fps = s.header.fps.unwrap_or(30.0);
        let (mut gpu, mut wall) = (vec![], vec![]);
        for i in 0..frames {
            let frame = Frame { width: w, height: h, time: 14.0 + i as f64 / fps, date: host::date(hour), theme: Theme::named("gruvbox")?, params: &[] };
            let start = Instant::now();
            r.timed(|r| r.draw(&s, &frame, None, false));
            unsafe { r.gl.finish() };
            wall.push(ms(start.elapsed()));
            gpu.extend(r.gpu_times(true).into_iter().map(ms));
        }
        if each {
            println!("{name} {}", gpu.iter().map(|t| format!("{t:.2}")).collect::<Vec<_>>().join(" "));
        } else {
            let (first, gpu, wall) = (gpu[0], sorted(gpu), sorted(wall));
            println!(
                "{name:<12} {fps:>4} {:>5.0} ms | {first:>7.2} {:>7.2} {:>7.2} {:>7.2} | {:>7.2} | {:>5.0}",
                ms(s.compile_time), percentile(&gpu, 50.0), percentile(&gpu, 95.0), gpu[gpu.len() - 1], percentile(&wall, 50.0), chip().map_or(0.0, |c| c.0)
            );
        }
        r.delete(s);
    }
    picture.delete(&r);
    Ok(())
}
