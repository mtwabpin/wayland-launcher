//! Runs the program the way the window does: previews over a socket, and the small pictures for lists. Without a window or a compositor.
//! Passes without doing anything where there is no graphics card.
use launcher_core::theme::Theme;
use launcher_shader::egl::{Egl, Target};
use launcher_shader::{Gallery, Look, Preview, Renderer, Scene, Shot, dmabuf, thumbs};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const PROGRAM: &str = env!("CARGO_BIN_EXE_launcher-wallpaper");

fn scene(text: &str) -> Scene {
    Scene {
        shader: "test".into(),
        text: Some(text.into()),
        params: BTreeMap::new(),
        values: BTreeMap::new(),
        photo: None,
        theme: Theme::default(),
        width: 64,
        height: 40,
        scale: 1.0,
        fps: 60.0,
    }
}

fn start(pixels: bool) -> Option<(Preview, Receiver<Shot>)> {
    let egl = Egl::new(Target::Surfaceless).inspect_err(|e| eprintln!("skipped: {e}")).ok()?;
    if !pixels && let Err(e) = dmabuf::Maker::new(&egl) {
        eprintln!("skipped: {e}");
        return None;
    }
    let (tx, shots) = channel();
    Some((Preview::start_as(Path::new(PROGRAM), pixels, move |shot| drop(tx.send(shot))).unwrap(), shots))
}

fn wait(shots: &Receiver<Shot>) -> Shot {
    shots.recv_timeout(Duration::from_secs(20)).expect("an answer")
}

/// Red says how far up, green how far right, blue is a setting.
const PLACE: &str = "// @param blue 0..1 = 0.2\nvoid mainImage(out vec4 c, in vec2 p) { c = vec4(p.y / resolution.y, p.x / resolution.x, blue + 0.001 * fract(time), 1.); }";

#[test]
fn pixels_arrive_the_right_way_up() {
    let Some((p, shots)) = start(true) else { return };
    p.show(&scene(PLACE));
    let Shot::Buffers { width: 64, height: 40, buffers } = wait(&shots) else { panic!("buffers first") };
    let Shot::Frame(n) = wait(&shots) else { panic!("then a frame") };
    let at = |pixels: &[u8], x: usize, y: usize| <[u8; 4]>::try_from(&pixels[(y * 64 + x) * 4..][..4]).unwrap();
    let pixels = buffers[n].read(40).unwrap();
    // Blue, green, red, alpha. In shaders y grows upwards, so the top row has the most red.
    let corners = [(0, 0), (63, 0), (0, 39)].map(|(x, y)| at(&pixels, x, y));
    assert_eq!((pixels.len(), corners), (64 * 40 * 4, [[51, 2, 252, 255], [51, 253, 252, 255], [51, 2, 3, 255]]));

    // Nothing more comes until the window asks. Then the other buffer has it.
    assert!(shots.recv_timeout(Duration::from_millis(200)).is_err());
    p.next();
    assert!(matches!(wait(&shots), Shot::Frame(m) if m == 1 - n));
    // A setting changes the picture at once, without new buffers.
    p.show(&Scene { params: [("blue".into(), 1.0)].into(), ..scene(PLACE) });
    let Shot::Frame(n) = wait(&shots) else { panic!("a frame") };
    assert_eq!(at(&buffers[n].read(40).unwrap(), 5, 5)[0], 255);
    // Another size: new buffers.
    p.show(&Scene { width: 10, height: 10, ..scene(PLACE) });
    assert!(matches!(wait(&shots), Shot::Buffers { width: 10, height: 10, .. }));
}

#[test]
fn frames_stay_on_the_graphics_card() {
    let Some((p, shots)) = start(false) else { return };
    p.show(&scene(PLACE));
    let Shot::Buffers { width, height, buffers } = wait(&shots) else { panic!("buffers first") };
    let Shot::Frame(n) = wait(&shots) else { panic!("then a frame") };
    // Opened again here, in another process than the one that draws, as the window does.
    let egl = Egl::new(Target::Surfaceless).unwrap();
    let r = Renderer::new(egl.gl()).unwrap();
    let canvas = dmabuf::open(&egl, &r, &buffers[n], width, height).unwrap();
    let pixels = canvas.read(&r, height); // Turned over by `read`, so this starts with the last row in memory: the lowest one.
    assert_eq!((&pixels[..4], &pixels[39 * 64 * 4..][..4]), (&[3, 2, 51, 255][..], &[252, 2, 51, 255][..]));
}

#[test]
fn keeps_to_the_rate_and_stops_with_the_picture() {
    let Some((p, shots)) = start(true) else { return };
    p.show(&Scene { fps: 20.0, ..scene(PLACE) });
    wait(&shots);
    wait(&shots);
    let begin = Instant::now();
    for _ in 0..10 {
        p.next();
        assert!(matches!(wait(&shots), Shot::Frame(_)));
    }
    assert!(begin.elapsed() >= Duration::from_millis(450), "{:?} for 10 frames at 20 a second", begin.elapsed());
    // One that doesn't move is drawn once.
    p.show(&scene("void mainImage(out vec4 c, in vec2 p) { c = vec4(1.); }"));
    wait(&shots); // The same size, so no new buffers.
    p.next();
    assert!(shots.recv_timeout(Duration::from_millis(300)).is_err());
}

#[test]
fn mistakes_are_reported_and_the_next_one_works() {
    let Some((p, shots)) = start(true) else { return };
    let problem = |s: Scene| {
        p.show(&s);
        match wait(&shots) {
            Shot::Problem(e) => e,
            other => panic!("{other:?}"),
        }
    };
    let e = problem(scene("\nvoid mainImage(out vec4 c, in vec2 p) { c = oops; }"));
    assert!(e.contains("test:2:"), "{e}");
    let endless = "void mainImage(out vec4 c, in vec2 p) { float x = 0.; while (true) x += sin(x); c = vec4(x); }";
    // It ends when the budget is spent. For a slow card a whole picture of that may still be too much.
    p.show(&Scene { width: 1920, height: 1080, ..scene(endless) });
    match wait(&shots) {
        Shot::Buffers { .. } => assert!(matches!(wait(&shots), Shot::Frame(_))),
        other => assert!(matches!(&other, Shot::Problem(e) if e.contains("too slow")), "{other:?}"),
    }
    let e = problem(Scene { text: None, shader: "photo".into(), ..scene("") });
    assert!(e.contains("needs a picture"), "{e}");
    problem(Scene { text: None, shader: "nothing".into(), ..scene("") });
    p.show(&Scene { text: None, shader: "koi".into(), width: 0, height: 99_999, ..scene("") });
    assert!(matches!(wait(&shots), Shot::Buffers { width: 1, height: 4096, .. }));
}

#[test]
fn nothing_comes_of_the_shader_before() {
    let Some((p, shots)) = start(true) else { return };
    let plain =
        |level: f32| scene(&format!("void mainImage(out vec4 c, in vec2 p) {{ c = vec4(vec3({level:?} + 0.0001 * fract(time)), 1.); }}"));
    assert!(p.show(&plain(0.0)));
    let Shot::Buffers { buffers, .. } = wait(&shots) else { panic!("buffers first") };
    wait(&shots);
    for i in 1..=30 {
        // A frame of the one before is on its way more often than not.
        p.next();
        std::thread::sleep(Duration::from_millis(i % 7));
        let level = if i % 2 == 0 { 0.0 } else { 1.0 };
        while shots.try_recv().is_ok() {}
        assert!(p.show(&plain(level)));
        // One of the shader before may have come just before `show`.
        let n = loop {
            let Shot::Frame(n) = wait(&shots) else { panic!("a frame") };
            if p.right() {
                break n;
            }
        };
        assert_eq!(buffers[n].read(40).unwrap()[0], (level * 255.0) as u8, "after {i} changes");
        assert!(!p.show(&plain(level)), "the same shader again");
    }
}

#[test]
fn a_new_one_takes_the_place_of_a_stuck_one() {
    if Egl::new(Target::Surfaceless).is_err() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("again-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("program");
    std::fs::write(
        &program,
        format!("#!/bin/sh\nmkdir '{}/first' 2> /dev/null && exec sleep 30\nexec '{PROGRAM}' \"$@\"\n", dir.display()),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (tx, shots) = channel();
    let p = Preview::start_as(&program, true, move |shot| drop(tx.send(shot))).unwrap();
    let plain = |level: f32| scene(&format!("void mainImage(out vec4 c, in vec2 p) {{ c = vec4(vec3({level:?}), 1.); }}"));
    let start = Instant::now();
    p.show(&plain(0.0));
    p.show(&plain(1.0));
    let Shot::Buffers { buffers, .. } = wait(&shots) else { panic!("buffers first") };
    let Shot::Frame(n) = wait(&shots) else { panic!("a frame") };
    assert!(p.right() && start.elapsed() > Duration::from_secs(2), "{:?}", start.elapsed());
    assert_eq!(buffers[n].read(40).unwrap()[0], 255, "the newest one");
    assert!(shots.recv_timeout(Duration::from_millis(300)).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ends_when_the_window_does() {
    let Some((p, shots)) = start(true) else { return };
    p.show(&scene(PLACE));
    wait(&shots);
    wait(&shots);
    drop(p);
    // The thread that listens has waited for the process, and reports no problem.
    loop {
        match shots.recv_timeout(Duration::from_secs(5)) {
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(Shot::Problem(e)) => panic!("{e}"),
            Ok(_) => {}
            Err(e) => panic!("{e}"),
        }
    }
}

/// A preview of a new shader starts with its small picture, and who moves on quickly doesn't wait for those in between.
#[test]
fn small_picture_comes_first() {
    if Egl::new(Target::Surfaceless).is_err() {
        return;
    }
    let (tx, shots) = channel();
    let p = Preview::start_as(Path::new(PROGRAM), true, move |shot| drop(tx.send((Instant::now(), shot)))).unwrap();
    let next = || shots.recv_timeout(Duration::from_secs(20)).expect("an answer");
    let show = |shader: &str| {
        assert!(p.show(&Scene { shader: shader.into(), text: None, width: 480, height: 300, fps: 0.0, ..scene("") }));
        Instant::now()
    };
    let small = |shader: &str| {
        let source = Gallery { folders: vec![] }.find(shader).unwrap();
        let mut pixels = thumbs::pixels(&source, &Look::from(&Theme::default()), (480, 300)).unwrap();
        pixels.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        pixels
    };
    show("koi");
    let (_, Shot::Buffers { buffers, .. }) = next() else { panic!("buffers first") };
    let (_, Shot::Frame(n)) = next() else { panic!("the small picture") };
    assert!(buffers[n].read(300).unwrap() == small("koi"));
    assert!(matches!(next().1, Shot::Frame(m) if m == 1 - n));
    let passed = ["jellyfish", "earth", "humpback", "dunes"];
    for shader in passed {
        show(shader);
    }
    let asked = show("mountains");
    let wanted = small("mountains");
    let first = loop {
        // On a busy computer one of those before can be on its way already.
        let (at, Shot::Frame(n)) = next() else { panic!("the small picture") };
        if buffers[n].read(300).unwrap() == wanted {
            break at;
        }
    };
    let (then, Shot::Frame(_)) = next() else { panic!("the shader") };
    eprintln!("small picture after {:?}, the shader itself after {:?}", first - asked, then - asked);
    assert!(shots.recv_timeout(Duration::from_millis(300)).is_err());
}

#[test]
fn small_pictures_are_made_once() {
    if Egl::new(Target::Surfaceless).is_err() {
        return;
    }
    let home = std::env::temp_dir().join(format!("thumbs-{}", std::process::id()));
    let (own, elsewhere, photo) = (home.join("data/launcher/shaders"), home.join("elsewhere.frag"), home.join("a photo.jpg"));
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("mine.frag"), "void mainImage(out vec4 c, in vec2 p) { c = accent; }").unwrap();
    std::fs::write(own.join("bad.frag"), "void mainImage(out vec4 c, in vec2 p) { c = nope; }").unwrap();
    std::fs::write(&elsewhere, "void mainImage(out vec4 c, in vec2 p) { c = vec4(p.y > .5 * resolution.y, 0., 0., 1.); }").unwrap();
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../shader/shaders/small/jellyfish.jpg"), &photo).unwrap();
    let run = || {
        let mut c = Command::new(PROGRAM);
        c.args(["thumbs", "--also", elsewhere.to_str().unwrap(), "--also", &format!("photo:{}", photo.display())]);
        c.env("XDG_CACHE_HOME", home.join("cache")).env("XDG_DATA_HOME", home.join("data"));
        let out = c.env("XDG_CONFIG_HOME", home.join("config")).env("XDG_STATE_HOME", home.join("state")).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    assert!(run().contains("bad:1:"));
    let files = || {
        let mut files: Vec<_> = std::fs::read_dir(home.join("cache/launcher/shaders")).unwrap().map(|f| f.unwrap()).collect();
        files.sort_by_key(|f| f.file_name());
        files.iter().map(|f| (f.path(), f.metadata().unwrap().modified().unwrap())).collect::<Vec<_>>()
    };
    let first = files();
    let names: Vec<_> = first.iter().map(|f| f.0.file_name().unwrap().to_str().unwrap().split('-').next().unwrap()).collect();
    // Only what isn't part of the program, and not the broken one.
    assert_eq!(names, ["elsewhere", "mine", "photo"]);
    let read = |file: &Path| {
        let picture = launcher_shader::photo::load(file, 9999).unwrap();
        assert_eq!(picture.size, thumbs::SIZE);
        picture.rgba
    };
    let red = |y: usize| read(&first[0].0)[(y * 320 + 160) * 4];
    assert!(red(20) > 240 && red(180) < 15, "{} above, {} below", red(20), red(180));
    let off: u64 = read(&first[2].0).iter().zip(read(&photo)).map(|(a, b)| a.abs_diff(b) as u64).sum();
    assert!(off < 5 * 320 * 200 * 4, "a photo looks like itself, but it is {off} off");
    run();
    assert_eq!(first, files());
    std::fs::remove_dir_all(home).unwrap();
}
