//! A shader of the user's is tried in a process with a limit for its memory, before the wallpaper itself compiles it.
//!   cargo test -p launcher-wallpaper --test try -- --ignored --nocapture      a table: how much memory for how much text
use launcher_shader::check::{Tried, alone};
use launcher_shader::guard::guard;
use launcher_shader::{Source, Studio};
use std::path::Path;
use std::sync::Once;

/// On the processor's driver, which needs the most memory, and without its cache.
fn quiet() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: each test comes here before it does anything else.
        unsafe {
            std::env::set_var("MESA_SHADER_CACHE_DISABLE", "1");
            if std::env::var_os("REAL_GPU").is_none() {
                std::env::set_var("LIBGL_ALWAYS_SOFTWARE", "1");
            }
        }
    });
}

fn attempt(text: &str, memory: u64) -> Result<Tried, String> {
    let source = Source { name: "test".into(), text: text.into(), path: None, builtin: false };
    alone(Path::new(env!("CARGO_BIN_EXE_launcher-wallpaper")), &source, memory)
}

/// Code of a kind, `n` times.
fn code(kind: &str, n: u32) -> String {
    let many = |s: &str| (0..n).map(|i| s.replace('#', &format!("{i}.0"))).collect::<String>();
    let vectors = |s: &str| format!("void mainImage(out vec4 c, in vec2 p) {{ c = vec4(p, p); {} }}", many(s));
    let matrices = |s: &str| format!("void mainImage(out vec4 c, in vec2 p) {{ mat4 m = mat4(p.x); {} c = m[0] + m[1] + m[2] + m[3]; }}", many(s));
    match kind {
        // Each calls the one before it twice.
        "tree" => {
            let mut text = String::from("float f0(float x) { return fract(x * 1.1); }\n");
            (1..=n).for_each(|i| text += &format!("float f{i}(float x) {{ return f{0}(x) + f{0}(x + {i}.0); }}\n", i - 1));
            text + &format!("void mainImage(out vec4 c, in vec2 p) {{ c = vec4(f{n}(p.x)); }}")
        }
        "sines" => vectors("c = sin(c * # + c.wzyx);"),
        "branches" => vectors("if (c.x > #) c = c.wzyx * #; else c.x += #;"),
        "short loops" => vectors("for (int i = 0; i < 32; i++) c = c * # + c.wzyx;"),
        "loops" => vectors("while (c.x > #) c = c * 0.9 - c.wzyx;"),
        "matrices" => matrices("m = m * m;"),
        "inverse" => matrices("m = inverse(m);"),
        "arrays" => format!("void mainImage(out vec4 c, in vec2 p) {{ float a[4000], b[4000]; a[int(p.x)] = p.y; {} c = vec4(b[int(p.y)]); }}", many("b = a; a[int(p.y)] = #;")),
        "nests" => format!(
            "void mainImage(out vec4 c, in vec2 p) {{ float a[32]; {} c = vec4(a[int(p.y)]); }}",
            many("for (int i = 0; i < 32; i++) for (int j = 0; j < 32; j++) a[i] += a[j] * #;")
        ),
        _ => panic!("{kind}"),
    }
}

#[test]
fn a_shader_that_needs_too_much_stops_only_its_own_process() {
    quiet();
    if let Err(e) = Studio::new() {
        return eprintln!("skipped: {e}");
    }
    assert!(matches!(attempt(&code("tree", 3), 400), Ok(Tried::Fine(_))));
    let result = attempt(&code("tree", 11), 100);
    assert!(matches!(&result, Ok(Tried::TooMuch(why)) if why.contains("100 MB")), "{result:?}");
    // What is wrong with the text itself is said as always.
    let e = attempt("void mainImage(out vec4 c, in vec2 p) { c = nothing; }", 400).unwrap_err();
    assert!(e.starts_with("test") && e.contains("nothing"), "{e}");
}

#[test]
#[ignore = "for people: it prints a table"]
fn table() {
    quiet();
    println!("{:<12} {:>7} {:>8} {:>8} {:>8}", "", "times", "words", "MB", "KB/word");
    let Ok(Tried::Fine(empty)) = attempt(&code("tree", 0), 450) else { panic!("the empty one") };
    println!("without any: {} MB", empty / 1024);
    for (kind, times) in [
        ("tree", &[9, 10, 11, 12][..]), ("sines", &[1000, 4000]), ("branches", &[1000, 4000]), ("short loops", &[200, 1000]), ("loops", &[500, 2500]),
        ("matrices", &[200, 1000]), ("inverse", &[20, 100]), ("arrays", &[5, 20]), ("nests", &[1, 4]),
    ] {
        for &n in times {
            let text = code(kind, n);
            let words = guard(&text).map_or(f64::NAN, |g| g.size);
            match attempt(&text, 450) {
                Ok(Tried::Fine(kb)) => println!("{kind:<12} {n:>7} {words:>8.0} {:>8} {:>8.2}", kb / 1024, (kb as f64 - empty as f64) / words),
                other => println!("{kind:<12} {n:>7} {words:>8.0} {other:?}"),
            }
        }
    }
}
