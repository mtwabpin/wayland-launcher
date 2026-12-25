//! What the shaders of the gallery really do in one pixel, and what the budget would cost them. They come without it, because they are tested.
//! Here they are treated like a file of the user's.
//!   cargo test -p launcher-shader --test turns                                        a small look at each, on the processor
//!   REAL_GPU=1 cargo test --release -p launcher-shader --test turns -- --ignored --nocapture      the tables, on the graphics card
use launcher_core::theme::Theme;
use launcher_shader::gallery::BUILTIN;
use launcher_shader::guard::{BUDGET, Trust, guard_with};
use launcher_shader::{Canvas, Frame, Header, Look, Order, Part, Pointer, START, Source, Studio, date};
use std::collections::BTreeMap;
use std::sync::Once;
use std::time::Duration;

fn studio() -> Option<Studio> {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if std::env::var_os("REAL_GPU").is_none() {
            // SAFETY: both tests come here first, and nothing else runs in this program.
            unsafe { std::env::set_var("LIBGL_ALWAYS_SOFTWARE", "1") };
        }
    });
    Studio::new().inspect(|s| eprintln!("{}", s.renderer.driver())).inspect_err(|e| eprintln!("skipped: {e}")).ok()
}

fn source(name: &str, builtin: bool) -> Source {
    let text = BUILTIN.iter().find(|b| b.0 == name).unwrap().1;
    Source { name: name.into(), text: text.into(), path: None, builtin }
}

/// The same shader, but it draws a number: how often its loops turn, or the steps they would pay for if all of them had to.
fn counting(name: &str, steps: bool) -> Source {
    let mut text = guard_with(&source(name, true).text, Trust::NoLoop).unwrap().text;
    let mut out = String::new();
    while let Some(at) = text.find("_go(") {
        let end = at + text[at..].find(')').unwrap();
        out += &format!("{}count_({}", &text[..at], if steps { &text[at + 4..end] } else { "1" });
        text = text[end..].into();
    }
    out += &text;
    let count = "highp int spent_ = 0; bool count_(highp int n) { spent_ += n; return true; }";
    let number = "vec4(vec3(spent_ & 255, (spent_ >> 8) & 255, (spent_ >> 16) & 255) / 255., 1.)";
    let text = if out.contains("mainImage") {
        // The settings are in comments, which `guard` leaves out.
        let settings: String = source(name, true).text.lines().filter(|l| l.starts_with("// @")).map(|l| l.to_string() + "\n").collect();
        format!(
            "{settings}{count} {}\nvoid mainImage(out vec4 c, in vec2 p) {{ picture_(c, p); c = {number}; }}",
            out.replace("mainImage", "picture_")
        )
    } else {
        // A whole program: the functions go after its first lines, and its picture is the only `out` of the program itself.
        let first = out.lines().position(|l| !l.trim().is_empty() && !l.trim().starts_with('#')).unwrap();
        let mut lines: Vec<&str> = out.lines().collect();
        lines.insert(first, count);
        let picture = lines.iter().find_map(|l| l.trim().strip_prefix("out vec4 ")?.strip_suffix(';')).unwrap().trim().to_string();
        let whole = lines.join("\n");
        assert_eq!(whole.matches("void main(").count(), 1);
        format!("{}\nvoid main() {{ picture_(); {picture} = {number}; }}", whole.replace("void main(", "void picture_("))
    };
    Source { name: name.into(), text, path: None, builtin: true }
}

/// The highest and the mean number over the picture, at several times of day, with the shader's own settings and all of them at their most.
fn count(s: &Studio, name: &str, steps: bool, size: (u32, u32), hours: &[f32]) -> (u32, f64) {
    let shader = s.renderer.compile(&counting(name, steps)).unwrap_or_else(|e| panic!("{e}"));
    let photo = Header::parse(&source(name, true).text).needs_photo.then(|| s.renderer.photo(&[200; 64 * 64 * 4], (64, 64)).unwrap());
    let all = shader.header.params.iter().map(|p| (p.id.clone(), p.max)).collect::<BTreeMap<_, _>>();
    let (mut most, mut sum, mut n) = (0, 0.0, 0.0);
    for params in [BTreeMap::new(), all] {
        for &hour in hours {
            let (params, values) = (params.clone(), BTreeMap::new());
            let look = Look::from(&Theme::default());
            let order = Order {
                shader: name.into(),
                size,
                params,
                values,
                photo: None,
                look,
                at: Some(START + hour as f64),
                hour: Some(hour),
                transparent: true,
            };
            let read = |rows: Vec<u8>| {
                for p in rows.chunks_exact(4) {
                    let v = p[0] as u32 | (p[1] as u32) << 8 | (p[2] as u32) << 16;
                    (most, sum, n) = (most.max(v), sum + v as f64, n + 1.0);
                }
                Ok(())
            };
            s.draw(&order, &shader, photo.as_ref(), read).unwrap();
        }
    }
    s.renderer.delete(shader);
    photo.into_iter().for_each(|p| s.renderer.delete_photo(p));
    (most, sum / n)
}

#[test]
fn ours_stay_far_below_the_budget() {
    let Some(s) = studio() else { return };
    for (name, _) in BUILTIN {
        let (most, _) = count(&s, name, true, (40, 25), &[12.0, 21.0]);
        assert!(most < BUDGET / 3, "{name} would pay for {most} of {BUDGET} steps");
    }
}

#[test]
#[ignore = "for people: it prints tables"]
fn tables() {
    let Some(mut s) = studio() else { return };
    println!("{:<12} {:>8} {:>8} {:>9} {:>9} {:>9} {:>7} {:>5}", "", "turns", "mean", "steps", "mean", "at most", "words", "asks");
    for (name, text) in BUILTIN {
        let hours = [0.0, 3.0, 6.5, 9.0, 12.0, 18.5, 21.0];
        let (turns, steps) = (count(&s, name, false, (640, 400), &hours), count(&s, name, true, (640, 400), &hours));
        let g = guard_with(text, Trust::NoLoop).unwrap();
        let asks = g.text.matches("_go(").count();
        println!("{name:<12} {:>8} {:>8.0} {:>9} {:>9.0} {:>9.0} {:>7.0} {asks:>5}", turns.0, turns.1, steps.0, steps.1, g.most, g.size);
    }
    let size = (1920, 1080);
    println!("\nms of the graphics card for {} x {}, the middle of 60 pictures of each kind, in turns", size.0, size.1);
    println!("{:<12} {:>9} {:>9} {:>9} {:>7} {:>7}", "", "without", "some ask", "all ask", "some", "all");
    let load = std::fs::read_to_string("/proc/loadavg").unwrap();
    for (name, _) in BUILTIN {
        let shaders = [(true, Trust::Countable), (false, Trust::Short(16384.0)), (false, Trust::NoLoop)]
            .map(|(ours, trust)| s.renderer.compile_with(&source(name, ours), trust).unwrap());
        let photo = shaders[0].header.needs_photo.then(|| s.renderer.photo(&[200; 64 * 64 * 4], (64, 64)).unwrap());
        let canvas = Canvas::new(&s.renderer, size.0, size.1).unwrap();
        let (look, none) = (Look::from(&Theme::default()), BTreeMap::new());
        let mut times = [vec![], vec![], vec![]];
        for i in 0..66 {
            for (shader, times) in shaders.iter().zip(&mut times) {
                let frame = Frame {
                    width: size.0,
                    height: size.1,
                    time: START + i as f64 / 7.0,
                    date: date(Some(21.0)),
                    scale: 1.0,
                    look: &look,
                    params: &none,
                    values: &none,
                    photo: photo.as_ref(),
                    pointer: Pointer::default(),
                };
                canvas.bind(&s.renderer);
                let timed = s.renderer.timed(|r| {
                    let all = Part { x: 0, y: 0, width: size.0, height: size.1 };
                    r.begin(shader, &frame, all, false);
                    r.rows(all, 0, all.height);
                });
                assert!(timed && s.renderer.finish(Duration::from_secs(8)), "no timer, or too slow");
                let ms = loop {
                    if let Some(t) = s.renderer.gpu_times().pop() {
                        break t;
                    }
                };
                // The first ones still finish the machine code.
                times.extend(ms.filter(|_| i >= 6).map(|t| t.as_secs_f64() * 1000.0));
            }
        }
        let [a, b, c] = times.map(|mut t| {
            t.sort_by(f64::total_cmp);
            t[t.len() / 2]
        });
        println!("{name:<12} {a:>9.3} {b:>9.3} {c:>9.3} {:>+6.1}% {:>+6.1}%", (b / a - 1.0) * 100.0, (c / a - 1.0) * 100.0);
        canvas.delete(&s.renderer);
        shaders.into_iter().for_each(|x| s.renderer.delete(x));
        photo.into_iter().for_each(|p| s.renderer.delete_photo(p));
    }
    println!("load before {} after {}", load.trim(), std::fs::read_to_string("/proc/loadavg").unwrap().trim());
}
