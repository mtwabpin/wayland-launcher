//! Without the counter in its loops each of these would freeze the desktop for ten seconds. So this runs on the processor, unless
//! REAL_GPU is set.
use launcher_core::theme::Theme;
use launcher_shader::{Gallery, Look, Order, Studio};
use std::time::{Duration, Instant};

#[test]
fn endless_loops_end() {
    if std::env::var_os("REAL_GPU").is_none() {
        // SAFETY: this is the only test in this program, and nothing else runs yet.
        unsafe { std::env::set_var("LIBGL_ALWAYS_SOFTWARE", "1") };
    }
    let Ok(s) = Studio::new() else { return eprintln!("skipped: no EGL") };
    eprintln!("{}", s.renderer.driver());
    let path = std::env::temp_dir().join(format!("endless-{}.frag", std::process::id()));
    for body in ["while (true) {}", "for (;;) {}", "do {} while (p.x > -1.0);", "for (int i = 0; i < 10; i++) i--;", "for (float f = 0.0; f < 1e9; f += 1.0) {}"] {
        std::fs::write(&path, format!("void mainImage(out vec4 c, in vec2 p) {{\n {body}\n c = vec4(1.0); }}")).unwrap();
        let o = Order {
            shader: path.to_str().unwrap().into(), size: (64, 64), params: [].into(), values: [].into(), photo: None, look: Look::from(&Theme::default()),
            at: None, hour: None, transparent: false,
        };
        let start = Instant::now();
        let (shader, _) = s.prepare(&Gallery { folders: vec![] }, &o).unwrap();
        let result = s.draw(&o, &shader, None, |_| Ok(()));
        eprintln!("{body:<45} {result:?} in {:?}", start.elapsed());
        assert!(start.elapsed() < Duration::from_secs(5), "{body}");
    }
    std::fs::remove_file(path).unwrap();
}
