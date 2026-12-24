//! Test tools for the panel, run inside the nested compositor: a scripted input method, a virtual pointer,
//! a start-up timer that watches from outside, and a sampler for a running process.

#[path = "../stats.rs"]
mod stats;

use anyhow::{Context as _, Result, bail};
use std::{
    io::{BufRead as _, BufReader, Write as _},
    os::fd::{AsFd as _, FromRawFd as _, OwnedFd},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_buffer, wl_compositor, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface},
};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
    zwp_input_method_v2::{self, ZwpInputMethodV2},
    zwp_input_popup_surface_v2::{self, ZwpInputPopupSurfaceV2},
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

const HELP: &str = "\
ui-testkit ime [hold-ms]                         type 日本 through an input method, step by step
ui-testkit pointer W H STEP...                   on an output of W x H logical pixels, STEP is one of
                                                 move:X,Y  click:X,Y  right:X,Y  wait:MS  wheel:X,Y,SECONDS,HZ,PIXELS
ui-testkit launch N PROGRAM [ARG...]             start a program N times, time its first frame from outside
ui-testkit sample PID SECONDS [LABEL]            CPU, wakeups, GPU and memory of a running process";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["ime", rest @ ..] => ime(rest.first().map_or(Ok(600), |ms| ms.parse())?),
        ["pointer", w, h, steps @ ..] => pointer(w.parse()?, h.parse()?, steps),
        ["launch", n, program, rest @ ..] => launch(n.parse()?, program, rest),
        ["sample", pid, seconds, rest @ ..] => sample(pid.parse()?, seconds.parse()?, rest.first().copied().unwrap_or("")),
        _ => bail!("{HELP}"),
    }
}

// ---------- Wayland ----------

#[derive(Default)]
struct State {
    active: bool,
    /// How many `done` events came: the serial every commit has to carry.
    serial: u32,
    rectangle: Option<(i32, i32, i32, i32)>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore ZwpInputMethodManagerV2);
delegate_noop!(State: ignore ZwlrVirtualPointerManagerV1);
delegate_noop!(State: ignore ZwlrVirtualPointerV1);

impl Dispatch<ZwpInputMethodV2, ()> for State {
    fn event(state: &mut Self, _: &ZwpInputMethodV2, event: zwp_input_method_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        println!("ime <- {event:?}");
        match event {
            zwp_input_method_v2::Event::Activate => state.active = true,
            zwp_input_method_v2::Event::Deactivate => state.active = false,
            zwp_input_method_v2::Event::Done => state.serial += 1,
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputPopupSurfaceV2, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwpInputPopupSurfaceV2,
        event: zwp_input_popup_surface_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_input_popup_surface_v2::Event::TextInputRectangle { x, y, width, height } = event {
            println!("ime <- cursor rectangle {x},{y} {width}x{height}");
            state.rectangle = Some((x, y, width, height));
        }
    }
}

fn connect() -> Result<(wayland_client::globals::GlobalList, EventQueue<State>)> {
    let connection = Connection::connect_to_env()?;
    Ok(registry_queue_init(&connection)?)
}

/// Lets events in for a while.
fn pump(queue: &mut EventQueue<State>, state: &mut State, time: Duration) -> Result<()> {
    let end = Instant::now() + time;
    while Instant::now() < end {
        queue.roundtrip(state)?;
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn ime(hold: u64) -> Result<()> {
    let (globals, mut queue) = connect()?;
    let qh = queue.handle();
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=1, ())?;
    let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 1..=1, ())?;
    let manager: ZwpInputMethodManagerV2 = globals.bind(&qh, 1..=1, ())?;
    let method = manager.get_input_method(&seat, &qh, ());
    let surface = compositor.create_surface(&qh, ());
    let popup = method.get_input_popup_surface(&surface, &qh, ());
    // A red box stands in for the list of candidates. The compositor puts it at the text cursor the panel reported.
    let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ())?;
    // SAFETY: a plain system call with a valid name; the result is checked.
    let file = unsafe { libc::memfd_create(c"box".as_ptr(), 0) };
    if file < 0 {
        bail!("memfd_create failed");
    }
    // SAFETY: the descriptor was just made and nobody else owns it.
    let mut file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(file) });
    file.write_all(&[0x20, 0x20, 0xff, 0xff].repeat(120 * 24))?;
    let pool = shm.create_pool(file.as_fd(), 120 * 24 * 4, &qh, ());
    let buffer = pool.create_buffer(0, 120, 24, 480, wl_shm::Format::Argb8888, &qh, ());
    let mut state = State::default();
    let start = Instant::now();
    while !state.active || state.serial == 0 {
        if start.elapsed() > Duration::from_secs(5) {
            bail!("no text field became active within 5 s");
        }
        pump(&mut queue, &mut state, Duration::from_millis(20))?;
    }
    let hold = Duration::from_millis(hold);
    surface.attach(Some(&buffer), 0, 0);
    surface.damage(0, 0, 120, 24);
    surface.commit();
    for text in ["n", "ni", "に", "にほ", "にほん"] {
        println!("ime -> preedit {text:?}");
        method.set_preedit_string(text.into(), text.len() as i32, text.len() as i32);
        method.commit(state.serial);
        pump(&mut queue, &mut state, hold)?;
    }
    println!("ime -> commit \"日本\"");
    method.commit_string("日本".into());
    method.commit(state.serial);
    pump(&mut queue, &mut state, hold)?;
    // A cancelled composition must leave nothing behind.
    println!("ime -> preedit \"ご\", then cancelled");
    method.set_preedit_string("ご".into(), 3, 3);
    method.commit(state.serial);
    pump(&mut queue, &mut state, hold)?;
    method.set_preedit_string(String::new(), 0, 0);
    method.commit(state.serial);
    pump(&mut queue, &mut state, hold)?;
    println!("ime rectangle {:?}", state.rectangle);
    popup.destroy();
    method.destroy();
    queue.roundtrip(&mut state)?;
    Ok(())
}

fn pointer(width: u32, height: u32, steps: &[&str]) -> Result<()> {
    let (globals, mut queue) = connect()?;
    let qh = queue.handle();
    let manager: ZwlrVirtualPointerManagerV1 = globals.bind(&qh, 1..=2, ())?;
    let device = manager.create_virtual_pointer(None, &qh, ());
    let mut state = State::default();
    let start = Instant::now();
    let ms = |start: Instant| start.elapsed().as_millis() as u32;
    let wait = |queue: &mut EventQueue<State>, state: &mut State, time: u64| pump(queue, state, Duration::from_millis(time));
    for step in steps {
        let (name, rest) = step.split_once(':').with_context(|| format!("what is {step}?"))?;
        let numbers: Vec<f64> = rest.split(',').map(str::parse).collect::<Result<_, _>>()?;
        let place = |device: &ZwlrVirtualPointerV1| {
            device.motion_absolute(ms(start), numbers[0] as u32, numbers[1] as u32, width, height);
            device.frame();
        };
        match (name, numbers.len()) {
            ("wait", 1) => wait(&mut queue, &mut state, numbers[0] as u64)?,
            ("move", 2) => {
                place(&device);
                wait(&mut queue, &mut state, 50)?;
            }
            ("click" | "right", 2) => {
                place(&device);
                wait(&mut queue, &mut state, 80)?;
                let button = if name == "click" { 0x110 } else { 0x111 };
                for pressed in [wl_pointer::ButtonState::Pressed, wl_pointer::ButtonState::Released] {
                    device.button(ms(start), button, pressed);
                    device.frame();
                    wait(&mut queue, &mut state, 60)?;
                }
            }
            ("wheel", 5) => {
                place(&device);
                wait(&mut queue, &mut state, 50)?;
                let (seconds, hz, pixels) = (numbers[2], numbers[3], numbers[4]);
                let begin = Instant::now();
                for i in 1..=(seconds * hz) as u32 {
                    // Down for the first half, back up for the second.
                    let sign = if i as f64 > seconds * hz / 2. { -1. } else { 1. };
                    device.axis_source(wl_pointer::AxisSource::Finger);
                    device.axis(ms(start), wl_pointer::Axis::VerticalScroll, pixels * sign);
                    device.frame();
                    queue.flush()?;
                    std::thread::sleep((Duration::from_secs_f64(i as f64 / hz)).saturating_sub(begin.elapsed()));
                }
                device.axis_source(wl_pointer::AxisSource::Finger);
                device.axis_stop(ms(start), wl_pointer::Axis::VerticalScroll);
                device.frame();
                wait(&mut queue, &mut state, 50)?;
            }
            _ => bail!("what is {step}?\n{HELP}"),
        }
    }
    device.destroy();
    queue.roundtrip(&mut state)?;
    Ok(())
}

// ---------- processes ----------

/// Microseconds since midnight UTC, the clock libwayland prints in front of every message.
fn wayland_clock() -> i64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `t` is a valid out pointer.
    unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &mut t) };
    t.tv_sec % 86_400 * 1_000_000 + t.tv_nsec / 1000
}

/// `[15:04:21.905882] ...` to microseconds since midnight.
fn stamp(line: &str) -> Option<i64> {
    let time = line.trim_start().strip_prefix('[')?.split(']').next()?;
    let mut total = 0.;
    for part in time.split(':') {
        total = total * 60. + part.trim().parse::<f64>().ok()?;
    }
    Some((total * 1e6) as i64)
}

/// The moments of a start as the Wayland protocol log shows them. The program can't make these up.
#[derive(Default)]
struct Seen {
    connect: Option<f64>,
    layer: Option<f64>,
    configure: Option<f64>,
    /// First commit with a picture in it.
    commit: Option<f64>,
    /// The compositor answering that commit: a frame that contains it was started.
    frame: Option<f64>,
}

fn launch(runs: usize, program: &str, args: &[&str]) -> Result<()> {
    let mut own = Vec::new();
    let mut lists: [Vec<f64>; 5] = Default::default();
    for _ in 0..runs {
        let (born, zero) = (stats::now_ns(), wayland_clock());
        let mut child = Command::new(program)
            .args(args)
            .env("UI_T0", born.to_string())
            .env("WAYLAND_DEBUG", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| program.to_owned())?;
        let log = child.stderr.take().context("no stderr")?;
        let reader = std::thread::spawn(move || {
            let mut seen = Seen::default();
            let (mut surface, mut attached, mut callback) = (None::<String>, false, None::<String>);
            for line in BufReader::new(log).lines().map_while(Result::ok) {
                let Some(at) = stamp(&line) else { continue };
                let at = (at - zero).rem_euclid(86_400_000_000) as f64 / 1000.;
                // Objects print as name#id or name@id, by version of libwayland.
                let line = line.replace('@', "#");
                let object = |name: &str| {
                    let rest = &line[line.find(&format!("{name}#"))? + name.len() + 1..];
                    Some(rest.chars().take_while(char::is_ascii_digit).collect::<String>())
                };
                seen.connect.get_or_insert(at);
                if line.contains("get_layer_surface(") {
                    seen.layer.get_or_insert(at);
                    surface = object("wl_surface");
                } else if line.contains("zwlr_layer_surface_v1#") && line.contains(".configure(") {
                    seen.configure.get_or_insert(at);
                }
                let mine = surface.is_some() && object("wl_surface") == surface && line.contains("->");
                if mine && line.contains(".attach(") {
                    attached = true;
                } else if mine && line.contains(".frame(") && seen.commit.is_none() {
                    callback = object("wl_callback").or_else(|| Some(line.split("wl_callback#").nth(1)?.trim_end_matches(')').to_owned()));
                } else if mine && line.contains(".commit(") && attached {
                    seen.commit.get_or_insert(at);
                } else if seen.commit.is_some() && line.contains(".done(") && callback.is_some() && object("wl_callback") == callback {
                    seen.frame.get_or_insert(at);
                }
            }
            seen
        });
        let out = child.stdout.take().context("no stdout")?;
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if let Some(ms) = line.strip_prefix("first_frame_ms ") {
                own.push(ms.trim().parse()?);
            }
        }
        child.wait()?;
        let seen = reader.join().ok().context("the reader died")?;
        for (list, value) in lists.iter_mut().zip([seen.connect, seen.layer, seen.configure, seen.commit, seen.frame]) {
            list.extend(value);
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    println!("app_says_shown        {}", stats::summary(&own));
    for (name, list) in ["connected", "layer_created", "configured", "first_picture_sent", "compositor_frame"].iter().zip(&lists) {
        println!("outside_{name:<18} {}", stats::summary(list));
    }
    Ok(())
}

fn sample(pid: i32, seconds: f64, label: &str) -> Result<()> {
    // Memory first: the longer a program idles, the more of it the kernel may have taken away.
    let memory = stats::memory(pid);
    let (cpu, switches, gpu, start) = (stats::cpu_time(pid), stats::switches(pid), stats::gpu(pid), Instant::now());
    std::thread::sleep(Duration::from_secs_f64(seconds));
    let took = start.elapsed().as_secs_f64();
    let (cpu2, switches2, gpu2) = (stats::cpu_time(pid), stats::switches(pid), stats::gpu(pid));
    if memory.rss == 0 || stats::memory(pid).rss == 0 {
        bail!("process {pid} is gone");
    }
    let mib = |kib: u64| kib as f64 / 1024.;
    println!(
        "{label:<30} cpu%={:.2} wakeups/s={:.1} gpu%={:.2} | rss={:.0} pss={:.0} own={:.0} peak_rss={:.0} | gpu vram={:.0} gtt={:.0} MiB",
        (cpu2 - cpu).as_secs_f64() / took * 100.,
        (switches2 - switches) as f64 / took,
        gpu2.gfx.saturating_sub(gpu.gfx).as_secs_f64() / took * 100.,
        mib(memory.rss),
        mib(memory.pss),
        mib(memory.own),
        mib(memory.peak),
        mib(gpu2.vram_kib),
        mib(gpu2.gtt_kib),
    );
    Ok(())
}
