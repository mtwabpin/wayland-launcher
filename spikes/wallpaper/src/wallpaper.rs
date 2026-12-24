//! The wallpaper process: one background surface per monitor, drawn with OpenGL ES.
//!
//! A surface draws only after the compositor's frame callback for the last frame, so one nobody can see stops by
//! itself. On top of that come the frame-rate cap (`Pace`) and the pauses: told to, idle, or behind a window.

use crate::args::{self, Args};
use crate::compiler::Compiler;
use crate::control::{self, Request};
use crate::pace::{self, Ns, Pace};
use crate::shader::{Frame, Renderer, Shader, Strip, Theme, egl, host};
use crate::stats::{percentile, sorted};
use khronos_egl::Surface as EglSurface;
use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use std::collections::{HashMap, VecDeque};
use std::os::unix::net::{UnixListener, UnixStream};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_callback::*, wl_compositor::WlCompositor, wl_output::*, wl_region::WlRegion, wl_registry::*, wl_seat::*, wl_surface::*};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::ext::idle_notify::v1::client::{ext_idle_notification_v1::*, ext_idle_notifier_v1::ExtIdleNotifierV1};
use wayland_protocols::wp::fractional_scale::v1::client::{wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, wp_fractional_scale_v1::*};
use wayland_protocols::wp::presentation_time::client::{wp_presentation::*, wp_presentation_feedback::*};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{zwlr_foreign_toplevel_handle_v1::*, zwlr_foreign_toplevel_manager_v1::*};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1::*, zwlr_layer_surface_v1::*};

const APP: &str = "shader-wallpaper";

struct Options {
    shader: String,
    /// Another shader for some monitors: name, shader.
    per_output: Vec<(String, String)>,
    theme: Theme,
    params: Vec<(String, f32)>,
    max_fps: f64,
    /// Ignore the shader's own frame rate. For measurements.
    fps: Option<f64>,
    render_scale: f64,
    start_time: f64,
    /// Pause on monitors with a window in one of these states. Off by default and not needed on Umbriel, where a covered
    /// surface gets no frame callbacks. Its window list also counts windows on workspaces that are not shown.
    behind_fullscreen: bool,
    behind_maximized: bool,
    /// Longest GPU job in milliseconds before a frame is drawn in strips, so other programs get a turn. 0 is never.
    job_ms: f64,
}

/// A monitor.
struct Screen {
    global: u32,
    output: WlOutput,
    name: String,
    /// Width, height in pixels, refresh in mHz.
    mode: (i32, i32, i32),
    turned: bool,
    view: Option<View>,
}

/// The wallpaper on a monitor.
struct View {
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: WpViewport,
    fraction: Option<WpFractionalScaleV1>,
    window: Option<(wayland_egl::WlEglSurface, EglSurface)>,
    logical: (u32, u32),
    /// The compositor's scale times 120, once it says so.
    scale: Option<u32>,
    buffer: (u32, u32),
    configured: bool,
    /// Draw once even when paused or hidden: first frame, new size, new shader.
    dirty: bool,
    /// Number of the frame the compositor hasn't called back for yet, and since when.
    waiting: Option<(u64, Ns)>,
    shader: Option<Rc<Shader>>,
    wanted: String,
    pace: Pace,
    /// Animation time in seconds. Stands still while nothing is drawn.
    clock: f64,
    seq: u64,
    last_gpu_ms: f64,
    behind: bool,
    stats: Stats,
}

#[derive(Default)]
struct Stats {
    since: Ns,
    draws: Vec<Ns>,
    presents: Vec<Ns>,
    gpu_ms: Vec<f64>,
    discarded: u64,
    vsync: bool,
}

#[derive(Default, Clone)]
struct Toplevel {
    fullscreen: bool,
    maximized: bool,
    minimized: bool,
    outputs: Vec<WlOutput>,
}

/// A shader on its way through the compiler.
struct Job {
    id: u64,
    spec: String,
    /// Set when it came from the control socket: who wants to know, and for which monitor (`None` is all).
    asked: Option<(UnixStream, Option<String>)>,
}

struct App {
    options: Options,
    qh: QueueHandle<App>,
    compositor: WlCompositor,
    layer_shell: ZwlrLayerShellV1,
    viewporter: WpViewporter,
    fractions: Option<WpFractionalScaleManagerV1>,
    presentation: Option<WpPresentation>,
    presentation_clock: u32,
    screens: Vec<Screen>,
    toplevels: HashMap<ZwlrForeignToplevelHandleV1, Toplevel>,
    egl: egl::Egl,
    renderer: Renderer,
    /// Which monitor each running GPU timer belongs to.
    timing: VecDeque<u32>,
    compiler: Compiler,
    next_id: u64,
    compiling: Vec<Job>,
    shaders: HashMap<String, Rc<Shader>>,
    told: bool,
    idle: bool,
    started: Ns,
    first_frame: Option<Ns>,
    first_present: Option<Ns>,
    error: Option<String>,
    quit: bool,
}

static QUIT: AtomicBool = AtomicBool::new(false);

pub fn run(mut a: Args) -> Result<(), String> {
    let started = pace::now();
    let seconds = a.number("--seconds", 0.1, 1e6)?;
    let idle = a.number("--idle", 0.1, 1e6)?;
    let socket = a.text("--socket")?.map_or_else(control::default_path, |s| Ok(s.into()))?;
    let normal = a.flag("--normal-priority");
    let quiet = a.flag("--quiet");
    let behind = a.text("--pause-behind")?;
    let options = Options {
        shader: a.text("--shader")?.unwrap_or("koi".into()),
        per_output: a.all("--output")?.iter().map(|o| o.split_once('=').map(|(n, s)| (n.into(), s.into())).ok_or(format!("--output looks like eDP-1=koi, not {o}"))).collect::<Result<_, String>>()?,
        theme: Theme::named(&a.text("--theme")?.unwrap_or("gruvbox".into()))?,
        params: args::params(&mut a)?,
        max_fps: a.number("--max-fps", 0.1, 1000.0)?.unwrap_or(60.0),
        fps: a.number("--fps", 0.1, 1000.0)?,
        render_scale: a.number("--render-scale", 0.1, 1.0)?.unwrap_or(1.0),
        start_time: a.number("--start-time", 0.0, 1e6)?.unwrap_or(14.0),
        behind_fullscreen: behind.is_some(),
        behind_maximized: match behind.as_deref() { None | Some("fullscreen") => false, Some("maximized") => true, Some(o) => return Err(format!("--pause-behind is fullscreen or maximized, not {o}")) },
        job_ms: a.number("--job-ms", 0.0, 1000.0)?.unwrap_or(1.0),
    };
    a.finish()?;

    let wake = Arc::new(eventfd(0, EventfdFlags::NONBLOCK | EventfdFlags::CLOEXEC).map_err(|e| e.to_string())?);
    if let Some(s) = seconds {
        // A thread of its own, so a hang in the driver or the compositor can't keep the wallpaper alive.
        let wake = wake.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f64(s));
            QUIT.store(true, Ordering::Relaxed);
            let _ = rustix::io::write(&*wake, &1u64.to_ne_bytes());
            std::thread::sleep(Duration::from_secs(1));
            eprintln!("{APP}: still running a second after --seconds {s}, stopping hard");
            unsafe { libc::_exit(124) }
        });
    }
    let listener = control::listen(&socket)?;
    let result = main_loop(options, &listener, idle, !normal, wake, started, quiet);
    let _ = std::fs::remove_file(&socket);
    result
}

fn main_loop(options: Options, listener: &UnixListener, idle: Option<f64>, low_priority: bool, wake: Arc<rustix::fd::OwnedFd>, started: Ns, quiet: bool) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("no Wayland compositor: {e}"))?;
    let (globals, mut queue) = registry_queue_init::<App>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    fn need<I: Proxy + 'static, U>(g: &GlobalList, qh: &QueueHandle<App>, max: u32, data: U) -> Result<I, String> where App: Dispatch<I, U>, U: Send + Sync + 'static {
        g.bind(qh, 1..=max, data).map_err(|e| format!("the compositor has no usable {}: {e}", I::interface().name))
    }
    let egl = egl::Egl::new(egl::Target::Wayland(conn.backend().display_ptr() as *mut _), low_priority)?;
    let renderer = Renderer::new(egl.gl())?;
    let compiler = Compiler::start(&egl, wake.clone())?;
    let mut app = App {
        compositor: need(&globals, &qh, 6, ())?,
        layer_shell: need(&globals, &qh, 4, ())?,
        viewporter: need(&globals, &qh, 1, ())?,
        fractions: need(&globals, &qh, 1, ()).ok(),
        presentation: need(&globals, &qh, 1, ()).ok(),
        presentation_clock: 0,
        screens: vec![],
        toplevels: HashMap::new(),
        egl, renderer, compiler,
        timing: VecDeque::new(),
        next_id: 0,
        compiling: vec![],
        shaders: HashMap::new(),
        told: false,
        idle: false,
        started,
        first_frame: None,
        first_present: None,
        error: None,
        quit: false,
        qh: qh.clone(),
        options,
    };
    if !quiet {
        eprintln!("{APP}: {}, low GPU priority: {}", app.renderer.driver(), app.egl.low_priority);
    }
    // Compile while the surfaces are being set up.
    let mut specs: Vec<String> = app.options.per_output.iter().map(|o| o.1.clone()).chain([app.options.shader.clone()]).collect();
    specs.sort();
    specs.dedup();
    for s in specs {
        app.compile(&s, None);
    }
    for g in globals.contents().clone_list() {
        if g.interface == WlOutput::interface().name {
            app.add_screen(globals.registry(), g.name, g.version);
        }
    }
    if app.options.behind_fullscreen {
        need::<ZwlrForeignToplevelManagerV1, ()>(&globals, &qh, 3, ())?;
    }
    if let Some(s) = idle {
        let seat: WlSeat = need(&globals, &qh, 1, ())?;
        let notifier: ExtIdleNotifierV1 = need(&globals, &qh, 1, ())?;
        notifier.get_idle_notification((s * 1000.0) as u32, &seat, &qh, ());
    }

    while !app.quit && !QUIT.load(Ordering::Relaxed) {
        queue.dispatch_pending(&mut app).map_err(|e| e.to_string())?;
        app.take_compiled();
        app.collect_gpu_times();
        let next = app.draw_due()?;
        conn.flush().map_err(|e| format!("lost the compositor: {e}"))?;
        let Some(read) = queue.prepare_read() else { continue };
        let wait = next.map(|t| (t - pace::now()).max(0));
        let wait = wait.map(|ns| Timespec { tv_sec: ns / 1_000_000_000, tv_nsec: ns % 1_000_000_000 });
        let wl = read.connection_fd();
        let mut fds = [PollFd::new(&wl, PollFlags::IN), PollFd::new(listener, PollFlags::IN), PollFd::new(&*wake, PollFlags::IN)];
        match poll(&mut fds, wait.as_ref()) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(e.to_string()),
        }
        let [wayland, control, woken] = [fds[0].revents(), fds[1].revents(), fds[2].revents()];
        if wayland.is_empty() {
            drop(read);
        } else {
            match read.read() {
                Ok(_) => {}
                Err(wayland_client::backend::WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(format!("lost the compositor: {e}")),
            }
        }
        if !woken.is_empty() {
            let _ = rustix::io::read(&*wake, &mut [0u8; 8][..]);
        }
        if !control.is_empty() {
            while let Ok((stream, _)) = listener.accept() {
                app.answer(stream);
            }
        }
    }
    app.renderer.gpu_times(true);
    if !quiet {
        println!("{}", app.status());
    }
    for s in std::mem::take(&mut app.screens) {
        app.remove_view(s.view);
    }
    let _ = conn.flush();
    Ok(())
}

impl App {
    fn add_screen(&mut self, registry: &WlRegistry, global: u32, version: u32) {
        let output: WlOutput = registry.bind(global, version.min(4), &self.qh, global);
        self.screens.push(Screen { global, output, name: String::new(), mode: (0, 0, 0), turned: false, view: None });
    }

    fn add_view(&mut self, i: usize) {
        let (qh, screen) = (&self.qh, &self.screens[i]);
        let surface = self.compositor.create_surface(qh, ());
        // Nothing under the wallpaper needs drawing, and clicks go past it.
        let (all, none) = (self.compositor.create_region(qh, ()), self.compositor.create_region(qh, ()));
        all.add(0, 0, i32::MAX, i32::MAX);
        surface.set_opaque_region(Some(&all));
        surface.set_input_region(Some(&none));
        all.destroy();
        none.destroy();
        let layer = self.layer_shell.get_layer_surface(&surface, Some(&screen.output), Layer::Background, APP.into(), qh, screen.global);
        layer.set_anchor(Anchor::all());
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let fraction = self.fractions.as_ref().map(|f| f.get_fractional_scale(&surface, qh, screen.global));
        let viewport = self.viewporter.get_viewport(&surface, qh, ());
        surface.commit();
        let wanted = self.options.per_output.iter().find(|o| o.0 == screen.name).map_or(&self.options.shader, |o| &o.1).clone();
        let shader = self.shaders.get(&wanted).cloned();
        self.screens[i].view = Some(View {
            surface, layer, viewport, fraction, wanted, shader,
            window: None,
            logical: (0, 0),
            scale: None,
            buffer: (0, 0),
            configured: false,
            dirty: true,
            waiting: None,
            pace: Pace::default(),
            clock: self.options.start_time,
            seq: 0,
            last_gpu_ms: 0.0,
            behind: false,
            stats: Stats { since: pace::now(), ..Stats::default() },
        });
        let wanted = self.screens[i].view.as_ref().unwrap().wanted.clone();
        if !self.shaders.contains_key(&wanted) && !self.compiling.iter().any(|c| c.spec == wanted) {
            self.compile(&wanted, None);
        }
        self.look_behind();
    }

    fn remove_view(&mut self, view: Option<View>) {
        let Some(v) = view else { return };
        if let Some((window, surface)) = v.window {
            let _ = self.egl.api.make_current(self.egl.display, None, None, Some(self.egl.context));
            let _ = self.egl.api.destroy_surface(self.egl.display, surface);
            drop(window);
        }
        if let Some(f) = v.fraction {
            f.destroy();
        }
        v.viewport.destroy();
        v.layer.destroy();
        v.surface.destroy();
    }

    fn view(&mut self, global: u32) -> Option<&mut View> {
        self.screens.iter_mut().find(|s| s.global == global)?.view.as_mut()
    }

    fn compile(&mut self, spec: &str, asked: Option<(UnixStream, Option<String>)>) {
        self.next_id += 1;
        self.compiler.ask(self.next_id, spec);
        self.compiling.push(Job { id: self.next_id, spec: spec.into(), asked });
    }

    fn take_compiled(&mut self) {
        while let Ok(done) = self.compiler.done.try_recv() {
            let i = self.compiling.iter().position(|c| c.id == done.id).expect("every result was asked for");
            let Job { spec, asked, .. } = self.compiling.remove(i);
            match done.result {
                Ok(s) => {
                    let ms = s.compile_time.as_secs_f64() * 1000.0;
                    self.error = None;
                    let shader = Rc::new(s);
                    self.shaders.insert(spec.clone(), shader.clone());
                    for v in self.screens.iter_mut().filter_map(|s| s.view.as_mut()).filter(|v| v.wanted == spec) {
                        v.shader = Some(shader.clone());
                        v.dirty = true;
                        v.last_gpu_ms = 0.0;
                    }
                    if let Some((client, output)) = asked {
                        // Monitors that are plugged in later get it too.
                        match output {
                            None => (self.options.shader, self.options.per_output) = (spec, vec![]),
                            Some(o) => {
                                self.options.per_output.retain(|p| p.0 != o);
                                self.options.per_output.push((o, spec));
                            }
                        }
                        control::reply(client, &format!("ok, compiled in {ms:.0} ms"));
                    }
                }
                Err(e) => {
                    eprintln!("{APP}: {e}");
                    // Monitors that have a picture keep it. One without gets the theme's background color.
                    let plain = format!("color:{}", self.options.theme.colors[0]);
                    let mut need_plain = false;
                    let known: Vec<(String, Rc<Shader>)> = self.shaders.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                    for v in self.screens.iter_mut().filter_map(|s| s.view.as_mut()).filter(|v| v.wanted == spec) {
                        let old = v.shader.as_ref().and_then(|s| known.iter().find(|k| Rc::ptr_eq(&k.1, s)));
                        v.wanted = old.map_or(plain.clone(), |k| k.0.clone());
                        need_plain |= old.is_none();
                    }
                    if need_plain {
                        self.compile(&plain, None);
                    }
                    if let Some((client, _)) = asked {
                        control::reply(client, &format!("error: {e}"));
                    }
                    self.error = Some(e);
                }
            }
        }
        // Free the programs nobody shows any more.
        let unused: Vec<String> = self.shaders.iter().filter(|(k, s)| Rc::strong_count(s) == 1 && **k != self.options.shader).map(|(k, _)| k.clone()).collect();
        for k in unused {
            if let Some(Ok(s)) = self.shaders.remove(&k).map(Rc::try_unwrap) {
                self.renderer.delete(s);
            }
        }
    }

    fn collect_gpu_times(&mut self) {
        for t in self.renderer.gpu_times(false) {
            let global = self.timing.pop_front().unwrap_or(0);
            if let (Some(t), Some(v)) = (t, self.view(global)) {
                v.last_gpu_ms = t.as_secs_f64() * 1000.0;
                if v.stats.gpu_ms.len() < 200_000 {
                    v.stats.gpu_ms.push(v.last_gpu_ms);
                }
            }
        }
    }

    /// Draws every monitor whose time has come. Returns when the next one is due.
    fn draw_due(&mut self) -> Result<Option<Ns>, String> {
        let mut soonest: Option<Ns> = None;
        for i in 0..self.screens.len() {
            let stopped = self.told || self.idle;
            let (fps, max_fps) = (self.options.fps, self.options.max_fps);
            let refresh_mhz = self.screens[i].mode.2;
            let Some(v) = self.screens[i].view.as_mut() else { continue };
            let Some(shader) = v.shader.clone() else { continue };
            if !v.configured {
                continue;
            }
            v.pace.cap = (1e9 / fps.or(shader.header.fps).unwrap_or(30.0).min(max_fps)) as Ns;
            if v.pace.refresh == 0 && refresh_mhz > 0 {
                v.pace.refresh = 1_000_000_000_000 / refresh_mhz as Ns;
            }
            let moves = shader.animated && !stopped && !v.behind && v.waiting.is_none();
            let due = if v.dirty { 0 } else if moves { v.pace.next() } else { continue };
            if due > pace::now() {
                soonest = Some(soonest.map_or(due, |s| s.min(due)));
                continue;
            }
            self.draw(i, &shader)?;
        }
        Ok(soonest)
    }

    fn draw(&mut self, i: usize, shader: &Shader) -> Result<(), String> {
        let screen = &mut self.screens[i];
        let (global, mode, turned) = (screen.global, screen.mode, screen.turned);
        let v = screen.view.as_mut().expect("only called for monitors with a view");
        // Until the compositor names a scale, the monitor's pixels tell it. Otherwise the first frame is blurry.
        let pixels = if turned { mode.1 } else { mode.0 };
        let scale = v.scale.map_or(if pixels > 0 { pixels as f64 / v.logical.0 as f64 } else { 1.0 }, |s| s as f64 / 120.0);
        let side = |n: u32| ((n as f64 * scale).round() * self.options.render_scale).round().max(1.0) as u32;
        let size = (side(v.logical.0), side(v.logical.1));
        let egl = &self.egl;
        let gl_error = |what: &str| format!("{what} failed: {:?}", egl.api.get_error());
        if v.window.is_none() {
            let window = wayland_egl::WlEglSurface::new(v.surface.id(), size.0 as i32, size.1 as i32).map_err(|e| e.to_string())?;
            let surface = unsafe { egl.api.create_window_surface(egl.display, egl.config, window.ptr() as *mut _, None) }.map_err(|e| format!("eglCreateWindowSurface failed: {e}"))?;
            egl.api.make_current(egl.display, Some(surface), Some(surface), Some(egl.context)).map_err(|_| gl_error("eglMakeCurrent"))?;
            // Never let EGL wait for the compositor: a hidden monitor would stop the visible ones.
            egl.api.swap_interval(egl.display, 0).map_err(|_| gl_error("eglSwapInterval"))?;
            v.window = Some((window, surface));
        }
        let (window, surface) = v.window.as_ref().unwrap();
        egl.api.make_current(egl.display, Some(*surface), Some(*surface), Some(egl.context)).map_err(|_| gl_error("eglMakeCurrent"))?;
        if v.buffer != size {
            window.resize(size.0 as i32, size.1 as i32, 0, 0);
            v.buffer = size;
        }
        v.viewport.set_destination(v.logical.0 as i32, v.logical.1 as i32);

        let now = pace::now();
        let moving = shader.animated && !(self.told || self.idle || v.behind);
        if moving {
            v.clock += v.pace.drawn(now) as f64 / 1e9;
        }
        let frame = Frame { width: size.0, height: size.1, time: v.clock, date: host::date(None), theme: self.options.theme, params: &self.options.params };
        let strips = if self.options.job_ms > 0.0 { (v.last_gpu_ms / self.options.job_ms).ceil().clamp(1.0, 32.0) as u32 } else { 1 };
        self.renderer.timed(|r| {
            if strips == 1 {
                return r.draw(shader, &frame, None, false);
            }
            for s in 0..strips {
                let y = size.1 * s / strips;
                r.draw(shader, &frame, Some(Strip { y, rows: size.1 * (s + 1) / strips - y }), false);
                unsafe { glow::HasContext::flush(&r.gl) };
            }
        });
        self.timing.push_back(global);

        v.seq += 1;
        v.waiting = Some((v.seq, now));
        v.dirty = false;
        v.surface.frame(&self.qh, (global, v.seq));
        if let Some(p) = &self.presentation {
            p.feedback(&v.surface, &self.qh, global);
        }
        egl.api.swap_buffers(egl.display, *surface).map_err(|_| gl_error("eglSwapBuffers"))?;
        if v.stats.draws.len() < 200_000 {
            v.stats.draws.push(now);
        }
        self.first_frame.get_or_insert_with(pace::now);
        Ok(())
    }

    /// Which monitors are behind a full-screen (or maximized) window, according to the window list.
    fn look_behind(&mut self) {
        let o = &self.options;
        let covers = |t: &&Toplevel| !t.minimized && ((o.behind_fullscreen && t.fullscreen) || (o.behind_maximized && t.maximized));
        let covered: Vec<WlOutput> = self.toplevels.values().filter(covers).flat_map(|t| t.outputs.clone()).collect();
        for s in &mut self.screens {
            if let Some(v) = &mut s.view {
                v.behind = covered.contains(&s.output);
            }
        }
    }

    fn answer(&mut self, stream: UnixStream) {
        match control::read(&stream) {
            Ok(Request::Pause) => self.told = true,
            Ok(Request::Resume) => self.told = false,
            Ok(Request::Quit) => self.quit = true,
            Ok(Request::Status) => return control::reply(stream, &self.status()),
            Ok(Request::MaxFps(f)) => self.options.max_fps = f,
            Ok(Request::Reset) => {
                self.collect_gpu_times();
                for v in self.screens.iter_mut().filter_map(|s| s.view.as_mut()) {
                    v.stats = Stats { since: pace::now(), ..Stats::default() };
                }
            }
            Ok(Request::Shader(spec, output)) => {
                let mut found = false;
                for s in &mut self.screens {
                    if output.as_ref().is_none_or(|o| *o == s.name) && let Some(v) = &mut s.view {
                        v.wanted = spec.clone();
                        found = true;
                    }
                }
                if !found {
                    return control::reply(stream, "error: no such monitor");
                }
                return self.compile(&spec, Some((stream, output)));
            }
            Err(e) => return control::reply(stream, &format!("error: {e}")),
        }
        control::reply(stream, "ok");
    }

    fn status(&mut self) -> String {
        self.collect_gpu_times();
        let now = pace::now();
        let since = |t: Option<Ns>| t.map_or(-1.0, |t| (t - self.started) as f64 / 1e6);
        let gaps = |t: &[Ns]| {
            let g = sorted(t.windows(2).map(|w| (w[1] - w[0]) as f64 / 1e6).collect());
            let at = |p| percentile(&g, p);
            if g.is_empty() { return "null".to_string() }
            format!("{{\"n\":{},\"min\":{:.2},\"p5\":{:.2},\"median\":{:.2},\"p95\":{:.2},\"max\":{:.2}}}", g.len(), g[0], at(5.0), at(50.0), at(95.0), at(100.0))
        };
        let screens: Vec<String> = self.screens.iter().filter_map(|s| {
            let v = s.view.as_ref()?;
            let gpu = sorted(v.stats.gpu_ms.clone());
            let seconds = (now - v.stats.since) as f64 / 1e9;
            Some(format!(
                "{{\"output\":\"{}\",\"mode\":\"{}x{}@{:.3}\",\"logical\":\"{}x{}\",\"scale\":{:.4},\"buffer\":\"{}x{}\",\"shader\":\"{}\",\"animated\":{},\"stale_with_date\":{},\"target_fps\":{:.2},\"vsync\":{},\"seconds\":{seconds:.2},\
                 \"frames\":{},\"presented\":{},\"discarded\":{},\"fps\":{:.2},\"draw_gap_ms\":{},\"present_gap_ms\":{},\"gpu_ms\":{},\"gpu_ms_p95\":{},\"time\":{:.3},\"waiting_ms\":{:.0},\"behind_window\":{}}}",
                s.name, s.mode.0, s.mode.1, s.mode.2 as f64 / 1000.0, v.logical.0, v.logical.1, v.scale.unwrap_or(0) as f64 / 120.0, v.buffer.0, v.buffer.1,
                control::escape(v.shader.as_ref().map_or("", |s| &s.name)), v.shader.as_ref().is_some_and(|s| s.animated), v.shader.as_ref().is_some_and(|s| s.uses_date), 1e9 / v.pace.period().max(1) as f64, v.stats.vsync,
                v.stats.draws.len(), v.stats.presents.len(), v.stats.discarded, v.stats.draws.len() as f64 / seconds, gaps(&v.stats.draws), gaps(&v.stats.presents),
                number(percentile(&gpu, 50.0)), number(percentile(&gpu, 95.0)), v.clock, v.waiting.map_or(0.0, |w| (now - w.1) as f64 / 1e6), v.behind
            ))
        }).collect();
        format!(
            "{{\"pid\":{},\"first_frame_ms\":{:.1},\"first_present_ms\":{:.1},\"paused\":{},\"idle\":{},\"error\":{},\"screens\":[{}]}}",
            std::process::id(), since(self.first_frame), since(self.first_present), self.told, self.idle,
            self.error.as_ref().map_or("null".into(), |e| format!("\"{}\"", control::escape(e))), screens.join(",")
        )
    }
}

fn number(n: f64) -> String {
    if n.is_finite() { format!("{n:.3}") } else { "null".into() }
}

impl Dispatch<WlRegistry, GlobalListContents> for App {
    fn event(app: &mut App, registry: &WlRegistry, event: wayland_client::protocol::wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<App>) {
        use wayland_client::protocol::wl_registry::Event;
        match event {
            Event::Global { name, interface, version } if interface == WlOutput::interface().name => app.add_screen(registry, name, version),
            Event::GlobalRemove { name } => {
                if let Some(i) = app.screens.iter().position(|s| s.global == name) {
                    let s = app.screens.remove(i);
                    app.remove_view(s.view);
                    if s.output.version() >= 3 {
                        s.output.release();
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, u32> for App {
    fn event(app: &mut App, _: &WlOutput, event: wayland_client::protocol::wl_output::Event, global: &u32, _: &Connection, _: &QueueHandle<App>) {
        use wayland_client::protocol::wl_output::Event;
        let Some(i) = app.screens.iter().position(|s| s.global == *global) else { return };
        let s = &mut app.screens[i];
        match event {
            Event::Name { name } => s.name = name,
            Event::Mode { flags: WEnum::Value(f), width, height, refresh } if f.contains(Mode::Current) => {
                s.mode = (width, height, refresh);
                if let Some(v) = &mut s.view {
                    v.pace.refresh = 0;
                }
            }
            Event::Geometry { transform: WEnum::Value(t), .. } => s.turned = matches!(t, Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270),
            Event::Done if s.view.is_none() => app.add_view(i),
            _ => {}
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, u32> for App {
    fn event(app: &mut App, layer: &ZwlrLayerSurfaceV1, event: wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::Event, global: &u32, _: &Connection, _: &QueueHandle<App>) {
        use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::Event;
        match event {
            Event::Configure { serial, width, height } => {
                layer.ack_configure(serial);
                if let Some(v) = app.view(*global) {
                    v.dirty |= v.logical != (width, height) || !v.configured;
                    v.logical = (width.max(1), height.max(1));
                    v.configured = true;
                }
            }
            Event::Closed => {
                if let Some(s) = app.screens.iter_mut().find(|s| s.global == *global) {
                    let v = s.view.take();
                    app.remove_view(v);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WpFractionalScaleV1, u32> for App {
    fn event(app: &mut App, _: &WpFractionalScaleV1, event: wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::Event, global: &u32, _: &Connection, _: &QueueHandle<App>) {
        if let wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && let Some(v) = app.view(*global)
        {
            // The first frame already has this size if the guess from the monitor's mode was right.
            let now = |n: u32| (n as f64 * scale as f64 / 120.0).round() as u32;
            v.dirty |= v.scale.is_some_and(|s| s != scale) || (v.scale.is_none() && v.configured && v.buffer != (now(v.logical.0), now(v.logical.1)));
            v.scale = Some(scale);
        }
    }
}

impl Dispatch<WlCallback, (u32, u64)> for App {
    fn event(app: &mut App, _: &WlCallback, _: wayland_client::protocol::wl_callback::Event, (global, seq): &(u32, u64), _: &Connection, _: &QueueHandle<App>) {
        if let Some(v) = app.view(*global)
            && v.waiting.is_some_and(|w| w.0 == *seq)
        {
            v.waiting = None;
        }
    }
}

impl Dispatch<WpPresentation, ()> for App {
    fn event(app: &mut App, _: &WpPresentation, event: wayland_protocols::wp::presentation_time::client::wp_presentation::Event, _: &(), _: &Connection, _: &QueueHandle<App>) {
        if let wayland_protocols::wp::presentation_time::client::wp_presentation::Event::ClockId { clk_id } = event {
            app.presentation_clock = clk_id;
        }
    }
}

impl Dispatch<WpPresentationFeedback, u32> for App {
    fn event(app: &mut App, _: &WpPresentationFeedback, event: wayland_protocols::wp::presentation_time::client::wp_presentation_feedback::Event, global: &u32, _: &Connection, _: &QueueHandle<App>) {
        use wayland_protocols::wp::presentation_time::client::wp_presentation_feedback::Event;
        let monotonic = app.presentation_clock == 1;
        let mut shown = None;
        if let Some(v) = app.view(*global) {
            match event {
                Event::Presented { tv_sec_hi, tv_sec_lo, tv_nsec, refresh, flags, .. } => {
                    let t = ((tv_sec_hi as i64) << 32 | tv_sec_lo as i64) * 1_000_000_000 + tv_nsec as i64;
                    let vsync = monotonic && refresh > 0 && matches!(flags, WEnum::Value(f) if f.contains(Kind::Vsync));
                    if refresh > 0 {
                        v.pace.refresh = refresh as Ns;
                    }
                    v.pace.vblank = vsync.then_some(t);
                    v.stats.vsync = vsync;
                    if v.stats.presents.len() < 200_000 {
                        v.stats.presents.push(t);
                    }
                    shown = Some(t);
                }
                Event::Discarded => v.stats.discarded += 1,
                _ => {}
            }
        }
        if let (None, Some(t), true) = (app.first_present, shown, monotonic) {
            app.first_present = Some(t);
        }
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for App {
    fn event(app: &mut App, _: &ExtIdleNotificationV1, event: wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::Event, _: &(), _: &Connection, _: &QueueHandle<App>) {
        use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::Event;
        match event {
            Event::Idled => app.idle = true,
            Event::Resumed => app.idle = false,
            _ => {}
        }
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for App {
    fn event(app: &mut App, _: &ZwlrForeignToplevelManagerV1, event: wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::Event, _: &(), _: &Connection, _: &QueueHandle<App>) {
        if let wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            app.toplevels.insert(toplevel, Toplevel::default());
        }
    }
    wayland_client::event_created_child!(App, ZwlrForeignToplevelManagerV1, [EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ())]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for App {
    fn event(app: &mut App, handle: &ZwlrForeignToplevelHandleV1, event: wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::Event, _: &(), _: &Connection, _: &QueueHandle<App>) {
        use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::{Event, State};
        let Some(t) = app.toplevels.get_mut(handle) else { return };
        match event {
            Event::State { state } => {
                let has = |s: State| state.chunks_exact(4).any(|c| u32::from_ne_bytes(c.try_into().unwrap()) == s as u32);
                (t.fullscreen, t.maximized, t.minimized) = (has(State::Fullscreen), has(State::Maximized), has(State::Minimized));
            }
            Event::OutputEnter { output } => t.outputs.push(output),
            Event::OutputLeave { output } => t.outputs.retain(|o| *o != output),
            Event::Closed => {
                app.toplevels.remove(handle);
                handle.destroy();
                app.look_behind();
            }
            Event::Done => app.look_behind(),
            _ => {}
        }
    }
}

delegate_noop!(App: ignore WlSurface);
delegate_noop!(App: ignore WlSeat);
delegate_noop!(App: WlCompositor);
delegate_noop!(App: WlRegion);
delegate_noop!(App: ZwlrLayerShellV1);
delegate_noop!(App: WpViewporter);
delegate_noop!(App: WpViewport);
delegate_noop!(App: WpFractionalScaleManagerV1);
delegate_noop!(App: ExtIdleNotifierV1);
