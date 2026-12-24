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
            gpu.extend(r.gpu_times(true).into_iter().flatten().map(ms));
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

/// `latency SECONDS`: stands in for the compositor or a browser. It gives the GPU a small job 120 times a second and
/// measures how long each takes to come back, which is how much a wallpaper holds other programs up.
pub fn latency(mut a: Args) -> Result<(), String> {
    let seconds = args::parse("seconds", &a.word().ok_or("latency needs SECONDS")?, 0.1, 600.0)?;
    a.finish()?;
    let egl = egl::Egl::new(egl::Target::Surfaceless, false)?;
    let mut r = Renderer::new(egl.gl())?;
    let _picture = Offscreen::new(&r, 1920, 1080)?;
    let s = r.compile("small", "void mainImage(out vec4 c, in vec2 p) { c = vec4(p / resolution, 0.0, 1.0); }")?;
    let frame = Frame { width: 1920, height: 1080, time: 0.0, date: [0.0; 4], theme: Theme::named("gruvbox")?, params: &[] };
    let (start, mut took) = (Instant::now(), vec![]);
    while start.elapsed().as_secs_f64() < seconds {
        let t = Instant::now();
        r.draw(&s, &frame, None, false);
        unsafe { r.gl.finish() };
        took.push(t.elapsed().as_secs_f64() * 1000.0);
        std::thread::sleep(Duration::from_micros(8333).saturating_sub(t.elapsed()));
    }
    let t = sorted(took);
    println!("{} jobs: median {:.2} ms, p95 {:.2}, p99 {:.2}, max {:.2}", t.len(), percentile(&t, 50.0), percentile(&t, 95.0), percentile(&t, 99.0), percentile(&t, 100.0));
    Ok(())
}
