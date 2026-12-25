//! A shader of the user's is tried in a process with a limit for its memory, before the wallpaper itself compiles it.
//!   cargo test -p launcher-wallpaper --test try -- --ignored --nocapture      a table: how much memory for how much text
use launcher_shader::check::{Tried, alone};
use launcher_shader::gallery::BUILTIN;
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
    let matrices =
        |s: &str| format!("void mainImage(out vec4 c, in vec2 p) {{ mat4 m = mat4(p.x); {} c = m[0] + m[1] + m[2] + m[3]; }}", many(s));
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
        "counted" => vectors("{ int i = 0; while (i < 32) { c = c * # + c.wzyx; i++; } }"),
        "textures" => vectors("c += texture(photo, c.xy * #);"),
        "pow" => vectors("c = pow(c, c.wzyx * #);"),
        "plain" => vectors("c = c.wzyx * c.x - normalize(c.yzwx + #);"),
        "arrays" => format!(
            "void mainImage(out vec4 c, in vec2 p) {{ float a[400], b[400]; a[int(p.x)] = p.y; {} c = vec4(b[int(p.y)]); }}",
            many("b = a; a[int(p.y)] = #;")
        ),
        "big arrays" => format!(
            "void mainImage(out vec4 c, in vec2 p) {{ float a[1400], b[1400]; a[int(p.x)] = p.y; {} c = vec4(b[int(p.y)]); }}",
            many("b = a; a[int(p.y)] = #;")
        ),
        "elements" => format!(
            "void mainImage(out vec4 c, in vec2 p) {{ float a[1400]; {} c = vec4(a[int(p.y)]); }}",
            many("a[int(p.x * #)] = a[int(p.y * #)];")
        ),
        "tables" => {
            let numbers: Vec<String> = (0..n).map(|i| format!("{i}.5")).collect();
            format!(
                "const float t[{n}] = float[{n}]({});\nvoid mainImage(out vec4 c, in vec2 p) {{ c = vec4(t[int(p.x)]); }}",
                numbers.join(",")
            )
        }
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
#[rustfmt::skip]
fn table() {
    quiet();
    let print = |kind: &str, n: u32, text: &str, empty: f64| {
        let words = guard(text).map_or_else(|e| e, |g| format!("{:.0}", g.size));
        let start = std::time::Instant::now();
        match attempt(text, 450) {
            Ok(Tried::Fine(kb)) => {
                let each = (kb as f64 - empty) / words.parse::<f64>().unwrap();
                println!("{kind:<12} {n:>6} {words:>8} {:>6} {each:>8.2} {:>6.1}", kb / 1024, start.elapsed().as_secs_f64());
            }
            Ok(Tried::TooMuch(why)) => println!("{kind:<12} {n:>6} {words:>8} {why:.60} {:.1}", start.elapsed().as_secs_f64()),
            Err(e) => println!("{kind:<12} {n:>6} {e:.90}"),
        }
    };
    println!("{:<12} {:>6} {:>8} {:>6} {:>8} {:>6}", "", "times", "words", "MB", "KB/word", "s");
    let Ok(Tried::Fine(empty)) = attempt(&code("tree", 0), 450) else { panic!("the empty one") };
    println!("without any: {} MB", empty / 1024);
    for (name, text) in BUILTIN {
        print(name, 1, text, empty as f64);
    }
    for (kind, times) in [
        ("tree", &[10, 12][..]), ("plain", &[500, 2000]), ("sines", &[300, 1000]), ("pow", &[300, 1000]), ("textures", &[300, 1000]), ("branches", &[1000, 4000]),
        ("short loops", &[50, 180]), ("counted", &[50, 100]), ("loops", &[50, 100]), ("matrices", &[200, 700]), ("inverse", &[20, 100]),
        ("arrays", &[1, 4, 16]), ("big arrays", &[1, 4]), ("elements", &[1, 100]), ("tables", &[2000, 6000]), ("nests", &[1, 4]),
    ] {
        for &n in times {
            print(kind, n, &code(kind, n), empty as f64);
        }
    }
}
