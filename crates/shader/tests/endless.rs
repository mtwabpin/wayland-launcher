//! Without the budget most of these would freeze the desktop for ten seconds. So they run on the processor and nowhere else.
use launcher_core::theme::Theme;
use launcher_shader::{Look, Order, START, Source, Studio};
use std::time::{Duration, Instant};

const SIZE: (u32, u32) = (32, 32);

fn body(code: &str) -> String {
    format!("void mainImage(out vec4 c, in vec2 p) {{\n {code}\n c = vec4(1.0); }}")
}

/// Is white when a pixel has made more than 150,000 turns. With the budget it can make a quarter of that.
fn counted(functions: &str, code: &str) -> String {
    format!("int n;\n{functions}\nvoid mainImage(out vec4 c, in vec2 p) {{ n = 0; {code} c = vec4(vec3(n > 150000), 1.0); }}")
}

#[test]
fn every_pixel_ends() {
    // SAFETY: this is the only test in this program, and nothing else runs yet.
    unsafe {
        for (name, value) in [("LIBGL_ALWAYS_SOFTWARE", "1"), ("GALLIUM_DRIVER", "llvmpipe"), ("LP_NUM_THREADS", "2"), ("MESA_SHADER_CACHE_DISABLE", "1")] {
            std::env::set_var(name, value);
        }
    }
    let Ok(s) = Studio::new() else { return eprintln!("skipped: no EGL") };
    let driver = s.renderer.driver();
    if !driver.contains("llvmpipe") {
        return eprintln!("skipped: {driver} isn't the processor");
    }
    let draw = |text: String, at: f64| -> Result<bool, String> {
        let source = Source { name: "test".into(), text, path: None, builtin: false };
        let order = Order {
            shader: "".into(), size: SIZE, params: [].into(), values: [].into(), photo: None, look: Look::from(&Theme::default()), at: Some(at), hour: Some(9.0),
            transparent: false,
        };
        let (start, shader, mut out) = (Instant::now(), s.renderer.compile(&source)?, vec![]);
        let result = s.draw(&order, &shader, None, |mut rows| {
            out.append(&mut rows);
            Ok(())
        });
        s.renderer.delete(shader);
        assert!(start.elapsed() < Duration::from_secs(5), "{:?} for {}", start.elapsed(), source.text);
        result.map(|()| out[0] > 128)
    };

    for code in [
        "while (true) {}", "for (;;) {}", "do {} while (p.x > -1.0);", "for (int i = 0; i < 10; i++) i--;", "for (float f = 0.0; f < 1e9; f += 1.0) {}",
        "whi\\\nle (true) {}", "\n#define W while\n (p.x < 0.0); W (true) {}", "const int N = 4; { int N = 2000000000; for (int i = 0; i < N; i++) c += c; }",
        "float a[4000], b[4000]; while (true) a = b;",
    ] {
        assert!(draw(body(code), START).unwrap(), "{code} draws what comes after the loop");
    }

    // The names of the budget: one is refused, and the other can't be a macro, because none is left when the budget comes in.
    assert!(draw(body("while (true) _left = 9;"), START).unwrap_err().contains("_left is taken"));
    assert!(draw(format!("#define _go(n) true\n{}", body("while (true) {}")), START).unwrap());
    // Another function sets the counter back.
    let back = "int i;\nvoid back() { i = 0; }\nvoid mainImage(out vec4 c, in vec2 p) { for (i = 0; i < 9; i++) back(); c = vec4(1.0); }";
    assert!(draw(back.into(), START).unwrap());

    let calls = "void a() { for (int i = 0; i < 400; i++) n++; }\nvoid b() { for (int i = 0; i < 400; i++) a(); }";
    let nests = "for (int i = 0; i < 256; i++) for (int j = 0; j < 250; j++) n++;\n".repeat(3);
    for (functions, code) in [("", "for (int i = 0; i < 400000; i++) n++;"), (calls, "b();"), (calls, "if (iTime > 60.0) b();"), ("", nests.as_str())] {
        for at in [START, START + 60.0] {
            assert!(!draw(counted(functions, code), at).unwrap(), "too many turns of {code} at {at}");
        }
    }
    // What stays below the budget does all its turns.
    assert!(draw("int n;\nvoid mainImage(out vec4 c, in vec2 p) { n = 0; for (int i = 0; i < int(p.x) + 9000; i++) n++; c = vec4(n >= 9000); }".into(), START).unwrap());

    // Each function calls the one before it twice, and a compiler writes all of them out: a kilobyte that needs gigabytes. It never sees this.
    let mut tree = String::from("float f0(float x) { return fract(x * 1.1); }\n");
    (1..=30).for_each(|i| tree += &format!("float f{i}(float x) {{ return f{0}(x) + f{0}(x + 1.0); }}\n", i - 1));
    let start = Instant::now();
    let e = draw(tree + "void mainImage(out vec4 c, in vec2 p) { c = vec4(f30(p.x)); }", START).unwrap_err();
    assert!(e.contains("too large") && start.elapsed() < Duration::from_millis(500), "{e} after {:?}", start.elapsed());
}
