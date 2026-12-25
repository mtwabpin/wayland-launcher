//! Draws small pictures on the graphics card, without a window. Passes without doing anything where there is no EGL.
use launcher_core::theme::Theme;
use launcher_shader::{Gallery, Look, Order, START, Source, Studio, gallery::BUILTIN};
use std::collections::BTreeMap;

fn studio() -> Option<Studio> {
    Studio::new().inspect_err(|e| eprintln!("skipped: {e}")).ok()
}

fn gallery() -> Gallery {
    Gallery { folders: vec![] }
}

fn order(shader: &str, size: (u32, u32)) -> Order {
    Order {
        shader: shader.into(),
        size,
        params: BTreeMap::new(),
        values: BTreeMap::new(),
        photo: None,
        look: Look::from(&Theme::default()),
        at: Some(START),
        hour: Some(9.0),
        transparent: false,
    }
}

fn pixels(s: &Studio, text: &str, o: &Order) -> Result<Vec<u8>, String> {
    let shader = s.renderer.compile(&Source { name: "test.frag".into(), text: text.into(), path: None, builtin: false })?;
    let mut out = vec![];
    let result = s.draw(o, &shader, None, |mut rows| {
        out.append(&mut rows);
        Ok(())
    });
    s.renderer.delete(shader);
    result.map(|()| out)
}

#[test]
fn every_built_in_shader_draws_something() {
    let Some(s) = studio() else { return };
    for (name, _) in BUILTIN {
        let o = order(name, (160, 100));
        if *name == "photo" {
            assert!(s.prepare(&gallery(), &o).err().unwrap().contains("needs a picture"));
            continue;
        }
        let (shader, _) = s.prepare(&gallery(), &o).unwrap();
        let mut colors = std::collections::HashSet::new();
        s.draw(&o, &shader, None, |rows| {
            colors.extend(rows.chunks_exact(4).map(|p| [p[0], p[1], p[2]]));
            Ok(())
        })
        .unwrap();
        assert!(colors.len() > 50, "{name} has only {} colours", colors.len());
        s.renderer.delete(shader);
    }
}

#[test]
fn pieces_make_the_same_picture_as_the_whole() {
    let Some(s) = studio() else { return };
    // 4 million pixels: several bands. Every pixel says where it is.
    let text = "void mainImage(out vec4 c, in vec2 p) { ivec2 i = ivec2(gl_FragCoord.xy); c = vec4(ivec3(i.x & 255, i.y & 255, (i.y >> 8) * 16 + (i.x >> 8)), 255.) / 255.; }";
    let o = order("", (3000, 1500));
    let got = pixels(&s, text, &o).unwrap();
    assert_eq!(got.len(), 3000 * 1500 * 4);
    for (x, row) in [(0, 0), (2999, 0), (17, 700), (2999, 1499), (0, 1499), (1234, 667)] {
        let y = 1499 - row;
        let want = [x & 255, y & 255, (y >> 8) * 16 + (x >> 8), 255].map(|v| v as u8);
        assert_eq!(got[(row * 3000 + x) * 4..][..4], want, "{x},{row}");
    }
}

#[test]
fn inputs_reach_the_shader() {
    let Some(s) = studio() else { return };
    let mut o = order("", (2, 2));
    let text = "// @param a 0..10 = 3\n// @param b 0..10 = 4 B @follow rain * 2\n// @param pick x|y|z = y\n\
                void mainImage(out vec4 c, in vec2 p) { c = vec4(a, b, pick * 10. + battery, 255.) / 255.; }";
    let first = |o: &Order| pixels(&s, text, o).map(|p| [p[0], p[1], p[2]]);
    // Without a word about the battery it is full.
    assert_eq!(first(&o), Ok([3, 4, 110]));
    o.values = [("rain".into(), 2.5), ("battery".into(), 7.0), ("unknown".into(), 1.0)].into();
    assert_eq!(first(&o), Ok([3, 5, 17]));
    // What the user picked wins over the live value, and stays inside the range.
    o.params = [("b".into(), 99.0), ("a".into(), f32::NAN)].into();
    assert_eq!(first(&o), Ok([3, 10, 17]));
    // Shadertoy's names, a name of our own that the shader uses for itself, and alpha left at 0.
    let toy = "const float scale = 2.;\nfloat dim(float x) { return x * scale; }\n\
               void mainImage(out vec4 fragColor, in vec2 fragCoord) { float time = iTime; fragColor = vec4(iResolution.x, dim(time), iDate.x, 0.) / 255.; }";
    assert_eq!(pixels(&s, toy, &o).unwrap()[..4], [2, 28, 255, 255]);
    let whole = "#version 300 es\n#extension GL_OES_standard_derivatives : enable\nprecision highp float;\nout vec4 o;\nvoid main() { int i = 0; while (i < 10) i++; o = vec4(i, gl_FragCoord.y * 2., 0, 255) / 255.; }";
    assert_eq!(pixels(&s, whole, &o).unwrap()[..4], [10, 3, 0, 255]);
}

#[test]
fn errors_name_the_line_of_the_file() {
    let Some(s) = studio() else { return };
    let o = order("", (16, 16));
    let e = pixels(&s, "// a comment\nvoid mainImage(out vec4 c, in vec2 p) {\n  c = vec4(nothere);\n}", &o).unwrap_err();
    assert!(e.contains("test.frag:3:") && e.contains("nothere") && e.contains("c = vec4(nothere);"), "{e}");
    let e = pixels(&s, "#version 300 es\nprecision highp float;\nout vec4 o;\nvoid main() {\n  o = vec4(1.0) + 1;\n}", &o).unwrap_err();
    assert!(e.contains("test.frag:5:"), "{e}");
    let e = pixels(&s, "void main() {}", &o).unwrap_err();
    assert!(e.contains("mainImage"), "{e}");
}

#[test]
fn slow_shaders_are_refused() {
    let Some(s) = studio() else { return };
    let text =
        "void mainImage(out vec4 c, in vec2 p) { float x = p.x; for (int i = 0; i < 60000; i++) x = sin(x) * 1.7 + p.y; c = vec4(x); }";
    let e = pixels(&s, text, &order("", (7680, 4320))).unwrap_err();
    assert!(e.starts_with("test.frag is too slow for this computer"), "{e}");
}

#[test]
fn the_guess_of_the_cost_is_about_right() {
    let Some(s) = studio() else { return };
    let o = order("earth", (1920, 1080));
    let (shader, _) = s.prepare(&gallery(), &o).unwrap();
    let (params, values) = (BTreeMap::new(), BTreeMap::new());
    let frame = launcher_shader::Frame {
        width: 1920,
        height: 1080,
        time: START,
        date: launcher_shader::date(Some(9.0)),
        scale: 1.0,
        look: &o.look,
        params: &params,
        values: &values,
        photo: None,
        pointer: Default::default(),
    };
    let guess = s.renderer.cost(&shader, &frame).unwrap();
    let canvas = launcher_shader::Canvas::new(&s.renderer, 1920, 1080).unwrap();
    let start = std::time::Instant::now();
    s.renderer.draw(&shader, &frame, false);
    s.renderer.finish(std::time::Duration::from_secs(2));
    let real = start.elapsed().as_secs_f64() * 1000.0;
    eprintln!("guess {guess:.1} ms, real {real:.1} ms");
    assert!(guess > real / 8.0 && guess < 400.0, "guess {guess:.1} ms, real {real:.1} ms");
    canvas.delete(&s.renderer);
}

#[test]
fn an_image_has_no_pointer_over_it() {
    let Some(s) = studio() else { return };
    let text =
        "void mainImage(out vec4 c, in vec2 p) { c = vec4(pointer.x < 0., pointerAge > 50., iMouse == vec4(0) && pressed == 0., 1); }";
    assert_eq!(pixels(&s, text, &order("", (2, 2))).unwrap()[..4], [255; 4]);
}
