//! Android's shaders, drawn by the processor, because nobody knows what a file from somewhere does to a graphics card.
//!
//! `AGSL_FOLDER=/some/folder cargo test -p launcher-shader --test agsl -- --nocapture` also draws all `.agsl` files in there, and says which work.
//! With `AGSL_SHEETS=/another/folder` it puts their pictures there.
use launcher_core::theme::Theme;
use launcher_shader::{Look, Order, Param, Photo, START, Source, Studio, agsl};
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Counts the memory of this program, without the driver's.
struct Counted;
static NOW: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

#[global_allocator]
static COUNTED: Counted = Counted;

// SAFETY: the system does the work, and gets exactly what came in.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        MOST.fetch_max(NOW.fetch_add(layout.size(), Relaxed) + layout.size(), Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        NOW.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(at, layout) }
    }
}

fn order(size: (u32, u32), at: f64) -> Order {
    Order {
        shader: "".into(),
        size,
        params: BTreeMap::new(),
        values: BTreeMap::new(),
        photo: None,
        look: Look::from(&Theme::default()),
        at: Some(at),
        hour: Some(9.0),
        transparent: false,
    }
}

fn source(text: &str) -> Source {
    Source { name: "test".into(), text: text.into(), path: Some("test.agsl".into()), builtin: false }
}

fn pixels(s: &Studio, text: &str, photo: Option<&Photo>, o: &Order) -> Result<Vec<u8>, String> {
    let (shader, mut out) = (s.renderer.compile(&source(text))?, vec![]);
    let result = s.draw(o, &shader, photo, |mut rows| {
        out.append(&mut rows);
        Ok(())
    });
    s.renderer.delete(shader);
    result.map(|()| out)
}

#[test]
fn shaders_of_android() {
    // SAFETY: this is the only test in this program, and nothing else runs yet.
    unsafe {
        for (name, value) in
            [("LIBGL_ALWAYS_SOFTWARE", "1"), ("GALLIUM_DRIVER", "llvmpipe"), ("LP_NUM_THREADS", "2"), ("MESA_SHADER_CACHE_DISABLE", "1")]
        {
            std::env::set_var(name, value);
        }
    }
    let Ok(s) = Studio::new() else { return eprintln!("skipped: no EGL") };
    let driver = s.renderer.driver();
    if !driver.contains("llvmpipe") {
        return eprintln!("skipped: {driver} isn't the processor");
    }
    samples(&s);
    if let Some(folder) = std::env::var_os("AGSL_FOLDER") {
        table(&s, Path::new(&folder));
    }
}

/// Every rule once more, now with what the driver makes of it.
fn samples(s: &Studio) {
    let o = order((8, 4), 2.0);
    let first = |text: &str| pixels(s, text, None, &o).map(|p| [p[0], p[1], p[2], p[3]]).unwrap_or_else(|e| panic!("{text}\n{e}"));
    let gives = |code: &str| first(&format!("half4 main(float2 p) {{ {code} }}"));

    // The place counts from the top left, in pixels.
    let places = pixels(s, "half4 main(float2 p) { return half4(floor(p), 0, 255) / 255; }", None, &o).unwrap();
    assert_eq!((&places[..4], &places[(3 * 8 + 5) * 4..][..4]), (&[0, 0, 0, 255][..], &[5, 3, 0, 255][..]));

    // Whole numbers, and letters that are numbers.
    assert_eq!(gives("half4 c = half4(0); c.a = 1; c.r += 2 * .5; float x = 1; return x > 0 ? c.r0ba : c;"), [255, 0, 0, 255]);
    assert_eq!(gives("half x = 1; return x.xx01.gbra * max(1, 0);"), [255, 0, 255, 255]);
    assert_eq!(gives("half2x2 m = half2x2(0, 1, 1, 0); float2 v = m * float2(1, 0) * 1; return v.xy01;"), [0, 255, 0, 255]);
    assert_eq!(
        gives("float a[2] = float[2](1, 0); int n = 1; n = min(n * 2, 1); return half4(a[n], a[0], pow(1, 2), 1);"),
        [0, 255, 255, 255]
    );
    // The functions that only Android has.
    assert_eq!(gives("return half4(saturate(half2(-1, 7)), saturate(2), 1);"), [0, 255, 255, 255]);
    assert_eq!(gives("return half4(toLinearSrgb(half3(.5)), 1);"), [55, 55, 55, 255]);
    assert_eq!(gives("return half4(fromLinearSrgb(toLinearSrgb(half3(.2, .5, .02))), 1);"), [51, 128, 5, 255]);
    assert_eq!(gives("return half4(unpremul(half4(.2, .1, 0, .4)).rgb, 1);"), [128, 64, 0, 255]);
    // The colour comes multiplied by its alpha, and the theme shows through.
    let bg = o.look.colors[0].map(|v| v * 255.0);
    let near = |got: [u8; 4], want: [f32; 4]| {
        assert!(got.iter().zip(want).all(|(g, w)| (*g as f32 - w).abs() <= 1.0), "{got:?} instead of {want:?}")
    };
    near(gives("return half4(.5, 0, 0, .5);"), [127.5 + bg[0] / 2.0, bg[1] / 2.0, bg[2] / 2.0, 255.0]);
    // Behind a wallpaper there is the colour of the theme, and nothing behind what plays once.
    let page = "uniform shader content; half4 main(float2 p) { return content.eval(p + 100); }";
    near(first(page), bg);
    near(first(&format!("// @once 1\n{page}\n")), bg);
    near(first("layout(color) uniform half4 bg; half4 main(float2 p) { return bg; }"), bg);

    // Inputs, and what they are without a phone.
    let inputs = "uniform float battery, charging, progress, seed, wallpaper, touchAge, time; uniform float2 cell, grid, origin, tilt, touch, resolution;\n\
                  float is(bool x) { return x ? 1 : 0; }\n";
    let is = |what: &str| first(&format!("{inputs}half4 main(float2 p) {{ return half4(is({what})); }}"))[0] == 255;
    for what in [
        "battery == 1 && charging == 1",
        "progress > .3 && progress < .7",
        "seed == 0 && tilt == half2(0)",
        "wallpaper == 1",
        "touch == half2(-1) && touchAge > 50",
        "time == 0",
        "resolution == half2(8, 4)",
        "abs(grid.x * cell.x + origin.x * 2 - 8) < .001 && origin.x >= 0",
    ] {
        assert!(is(what), "{what}");
    }
    let moving = "// @animated\nuniform float time; uniform float2 iResolution; uniform float iTime; half4 main(float2 p) { return half4(time, iTime, iResolution.x, 255) / 255; }";
    assert_eq!(first(moving), [2, 2, 8, 255]);
    let mut with = order((8, 4), 2.0);
    with.values = [("battery".into(), 60.0), ("charging".into(), 0.0), ("weather.rain".into(), 0.5)].into();
    with.params = [("patch".into(), 7.0)].into();
    let live = "uniform float battery; uniform float charging; uniform float patch;\n// @param patch 0..9 = 1 A word that is taken here\nuniform float level;\n\
                // @param level 0..200 = 10 Level @follow battery\nhalf4 main(float2 p) { return half4(battery * 100 + charging, patch, level, 255) / 255; }";
    assert_eq!(pixels(s, live, None, &with).unwrap()[..4], [60, 7, 120, 255]);

    // Settings can have names that mean something on Shadertoy or in the launcher's own files.
    let named = "// @param iTime 0..9 = 4 A\n// @param photoAt 0..9 = 5 B\nuniform float iTime, photoAt; half4 main(float2 p) { return half4(iTime, photoAt, 0, 255) / 255; }";
    assert_eq!(first(named), [4, 5, 0, 255]);

    // The photo, read in its own pixels, with the first row at the top.
    let photo = s.renderer.photo(&[[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [9, 9, 9, 255]].concat(), (2, 2)).unwrap();
    let picture = "// @image back Photo\nuniform shader back;\nuniform float2 backSize;\nhalf4 main(float2 p) { return half4(back.eval(float2(1.5, .5)).rg, back.eval(float2(.5, 1.5)).b, backSize.x / 2); }";
    assert_eq!(pixels(s, picture, Some(&photo), &o).unwrap()[..4], [0, 255, 255, 255]);
    assert_eq!(
        first(&picture.replace("return", "if (backSize.x == 0) return half4(1);\n return")),
        [255; 4],
        "without a photo its size is 0"
    );
    s.renderer.delete_photo(photo);

    // The driver's messages, with the line as it is in the file.
    let e = pixels(s, "// a\nuniform shader content; // b\nhalf4 main(float2 p) {\n  half4 c = nothere;\n  return c;\n}", None, &o)
        .unwrap_err();
    assert!(e.contains("test:4:") && e.contains("half4 c = nothere;"), "{e}");
    let e = pixels(s, "\n#define A 1\nhalf4 main(float2 p) { return half4(1); }", None, &o).unwrap_err();
    assert!(e.starts_with("test: line 2: "), "{e}");
    assert!(pixels(s, "// @text\nhalf4 main(float2 p) { return half4(1); }", None, &o).unwrap_err().contains("text on the page behind it"));

    // The budget counts here too, also when a file has names like those of the budget.
    for code in [
        "while (true) {}", "for (;;) { float _left = 1; }", "int _left = 9; while (true) _left = 9;", "for (int i = 0; i < 9; i++) i--;",
        "do {} while (p.x > -1);",
    ] {
        let start = Instant::now();
        assert_eq!(gives(&format!("{code} return half4(1);")), [255; 4], "{code}");
        assert!(start.elapsed() < Duration::from_secs(5), "{code}");
    }
    let own = "bool _go(int n) { return true; }\nhalf4 main(float2 p) { while (_go(1)) {} return half4(1); }";
    assert_eq!(first(own), [255; 4]);
}

const TILE: (u32, u32) = (240, 150);

fn files(folder: &Path, out: &mut Vec<PathBuf>) {
    for f in std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path()) {
        if f.is_dir() {
            files(&f, out)
        } else if f.extension().is_some_and(|e| e == "agsl") {
            out.push(f)
        }
    }
}

fn table(s: &Studio, folder: &Path) {
    let mut all = vec![];
    files(folder, &mut all);
    all.sort();
    let photo: Vec<u8> = (0..300 * 200)
        .flat_map(|i| [(i % 300 * 255 / 300) as u8, (i / 300 * 255 / 200) as u8, if (i / 20 + i / 6000) % 2 == 0 { 200 } else { 40 }, 255])
        .collect();
    let photo = s.renderer.photo(&photo, (300, 200)).unwrap();
    let (mut results, mut pictures): (BTreeMap<String, usize>, Vec<Vec<u8>>) = (BTreeMap::new(), vec![]);
    let (mut slowest, mut largest) = ((Duration::ZERO, String::new()), (0, String::new()));
    println!("{:44} {:>8} {:>8} {:>8}  result", "file", "ms", "KB", "draw ms");
    for file in &all {
        let name = file.strip_prefix(folder).unwrap().display().to_string();
        let Ok(text) = std::fs::read_to_string(file) else { continue };
        let before = NOW.load(Relaxed);
        MOST.store(before, Relaxed);
        let start = Instant::now();
        let translated = agsl::translate(&text);
        let (took, memory) = (start.elapsed(), MOST.load(Relaxed) - before);
        drop(translated);
        slowest = slowest.max((took, name.clone()));
        largest = largest.max((memory, name.clone()));

        let header = source(&text).header();
        let start = Instant::now();
        let draw = |at: f64| pixels(s, &text, header.photo.is_some().then_some(&photo), &order(TILE, header.still.unwrap_or(at)));
        let mut picture = vec![];
        let (group, why) = match draw(START) {
            Err(_) if header.needs_page => ("needs text behind it", String::new()),
            Err(e) => ("doesn't work", e),
            Ok(p) => {
                let colors: HashSet<&[u8; 4]> = p.as_chunks().0.iter().collect();
                let moves = !header.animated || header.still.is_some() || draw(START + 5.0).is_ok_and(|other| other != p);
                picture = p.clone();
                let problems: Vec<_> = header.problems.iter().map(|(line, p)| format!("line {line}: {p}")).collect();
                match colors.len() {
                    0..2 => ("one colour", format!("{:?}", &p[..4])),
                    _ if !moves => ("stands still", String::new()),
                    2..50 => ("few colours", colors.len().to_string()),
                    _ => ("works", problems.join(", ")),
                }
            }
        };
        println!(
            "{name:44} {:>8.2} {:>8} {:>8.0}  {group}{}{why}",
            took.as_secs_f64() * 1e3,
            memory / 1024,
            start.elapsed().as_secs_f64() * 1e3,
            if why.is_empty() { "" } else { ": " }
        );
        *results.entry(group.into()).or_default() += 1;
        pictures.push(picture);
    }
    s.renderer.delete_photo(photo);
    let most = |p: &Param| p.follow.is_some();
    let follow = all.iter().filter_map(|f| std::fs::read_to_string(f).ok()).filter(|t| source(t).header().params.iter().any(most)).count();
    println!("{} files: {results:?}. {follow} follow a live value.", all.len());
    println!("slowest translation {:?} ({}), most memory {} KB ({})", slowest.0, slowest.1, largest.0 / 1024, largest.1);
    let memory = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    println!("{}", memory.lines().find(|l| l.starts_with("VmHWM")).unwrap_or_default());
    if let Some(folder) = std::env::var_os("AGSL_SHEETS") {
        sheets(Path::new(&folder), &pictures);
    }
}

/// Eight beside each other, nine rows on a sheet, in the order of the table.
fn sheets(folder: &Path, pictures: &[Vec<u8>]) {
    let (w, h) = (TILE.0 as usize * 4, TILE.1 as usize);
    for (n, part) in pictures.chunks(72).enumerate() {
        let mut sheet = vec![0; w * 8 * h * 9];
        for (i, p) in part.iter().enumerate() {
            for (row, line) in p.chunks_exact(w).enumerate() {
                let at = ((i / 8 * h + row) * 8 + i % 8) * w;
                sheet[at..at + w - 8].copy_from_slice(&line[..w - 8]);
            }
        }
        image::save_buffer(folder.join(format!("sheet-{n}.png")), &sheet, TILE.0 * 8, TILE.1 * 9, image::ColorType::Rgba8).unwrap();
    }
}
