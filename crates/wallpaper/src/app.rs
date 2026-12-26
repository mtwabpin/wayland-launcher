//! The process: monitors, messages, what is chosen, and why it stands still.
use crate::again;
use crate::battery::{self, Battery};
use crate::compiler::{Compiled, Compiler, Done, Job, Key};
use crate::pace::{MS, Ns, now};
use crate::server::{self, Ask, done, failed};
use crate::view::{Next, Rules, Scene, Tools, View};
use crate::wake::Wake;
use launcher_core::NAME;
use launcher_core::config::OnBattery;
use launcher_core::ipc::{Response, Wallpaper};
use launcher_core::theme::Theme;
use launcher_shader::egl::{Egl, Target};
use launcher_shader::gallery::INSTEAD;
use launcher_shader::{Choice, Gallery, Look, Renderer, Saved, Shown, Source, Trying, client};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, SyncSender, channel};
use std::time::Duration;
use wayland_client::globals::{GlobalList, registry_queue_init};
use wayland_client::protocol::{
    wl_compositor::WlCompositor, wl_output::WlOutput, wl_pointer::WlPointer, wl_registry::WlRegistry, wl_seat::WlSeat,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::ExtIdleNotificationV1, ext_idle_notifier_v1::ExtIdleNotifierV1,
};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::WpCursorShapeDeviceV1, wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::presentation_time::client::wp_presentation::WpPresentation;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1::ZwlrLayerShellV1, zwlr_layer_surface_v1::ZwlrLayerSurfaceV1};

/// On battery with "slow": enough for clouds and water.
const SLOW: f64 = 15.0;
/// The reason for standing still that the user gives.
pub const USER: &str = "user";

/// A monitor stays empty this long at the start, before it gets one of our wallpapers in place of one that isn't ready.
const SOON: Ns = 1000 * MS;

pub struct Options {
    pub state: PathBuf,
    pub power_supply: PathBuf,
    /// Ends by itself, for tests.
    pub seconds: Option<f64>,
    /// What the process before this one has counted.
    pub after_reset: Option<Trying>,
}

/// A monitor.
pub struct Screen {
    pub global: u32,
    pub output: WlOutput,
    pub name: String,
    /// Width and height in pixels, refresh in mHz.
    pub mode: (i32, i32, i32),
    pub turned: bool,
    /// All its details have arrived.
    pub known: bool,
    pub view: Option<View>,
}

/// Something in the compiler, and what to do with it.
struct Pending {
    id: u64,
    key: Key,
    reply: Option<SyncSender<Response>>,
    /// What the user asked for: it is remembered only once it works.
    choice: Option<(Option<String>, Choice)>,
    since: Ns,
}

pub struct App {
    pub qh: QueueHandle<App>,
    compositor: WlCompositor,
    layer_shell: ZwlrLayerShellV1,
    viewporter: WpViewporter,
    fractions: Option<WpFractionalScaleManagerV1>,
    presentation: Option<WpPresentation>,
    pub presentation_clock: u32,
    idle_notifier: Option<ExtIdleNotifierV1>,
    seat: Option<WlSeat>,
    /// Without it the cursor would keep the shape it had over the last window, so then there is no pointer input at all.
    pub cursors: Option<WpCursorShapeManagerV1>,
    pub pointer: Option<(WlPointer, WpCursorShapeDeviceV1)>,
    /// The monitor whose wallpaper has the pointer.
    pub under_pointer: Option<u32>,
    idle_notification: Option<ExtIdleNotificationV1>,
    pub screens: Vec<Screen>,
    egl: Egl,
    renderer: Renderer,
    timing: VecDeque<(u32, bool)>,
    compiler: Compiler,
    next_id: u64,
    pending: Vec<Pending>,
    ready: HashMap<Key, Rc<Compiled>>,
    /// Didn't compile, was too slow, or took the wallpaper down twice. Not tried again before the user chooses it or the process starts
    /// again, also when the file changes: `files_changed` only looks at those that run. One of these keeps its old picture when it breaks,
    /// and isn't in here.
    broken: BTreeMap<Key, String>,
    /// For a monitor whose wallpaper doesn't work or isn't ready yet. Only a colour, until `instead` is needed.
    stand_in: Rc<Compiled>,
    saved: Saved,
    state: PathBuf,
    look: Look,
    values: BTreeMap<String, f32>,
    paused: BTreeSet<String>,
    battery: Battery,
    pub idle: bool,
    watcher: Option<OwnedFd>,
    watched: BTreeSet<PathBuf>,
    /// Since when all shaders are ready and on: what `saved.trying` calls running well.
    good_since: Option<Ns>,
    error: Option<String>,
    quit: bool,
}

/// What is on a monitor. The scene of one that stands in has the key of the one that it is there for.
fn shown<'a>(view: &'a View, stand_in: &'a Rc<Compiled>) -> Option<Shown<'a>> {
    let scene = view.scene.as_ref()?;
    let instead = Rc::ptr_eq(&scene.compiled, stand_in);
    Some(Shown { chosen: &scene.key.shader, stand_in: instead.then_some(&stand_in.source.name) })
}

pub fn run(options: Options) -> Result<(), String> {
    let wake = Wake::new()?;
    if let Some(s) = options.seconds {
        // A thread of its own, so that a hang in the driver or the compositor can't keep the wallpaper alive.
        let wake = wake.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f64(s));
            wake.quit();
            std::thread::sleep(Duration::from_secs(1));
            say!("Still running a second after --seconds {s}, stopping hard");
            // SAFETY: ends the process at once.
            unsafe { libc::_exit(124) }
        });
    }
    let (_server, asks) = server::listen(wake.clone())?;
    main_loop(options, &wake, &asks)
}

fn bind<I: Proxy + 'static>(g: &GlobalList, qh: &QueueHandle<App>, max: u32) -> Result<I, String>
where
    App: Dispatch<I, ()>,
{
    g.bind(qh, 1..=max, ()).map_err(|e| format!("This compositor can't show a wallpaper, it has no {}: {e}", I::interface().name))
}

fn main_loop(options: Options, wake: &Wake, asks: &Receiver<Ask>) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("No Wayland compositor: {e}"))?;
    let (globals, mut queue) = registry_queue_init::<App>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let egl = Egl::new(Target::Wayland(conn.backend().display_ptr() as *mut _))?;
    let renderer = Renderer::new(egl.gl())?;
    let gallery = Gallery::default();
    let compiler = Compiler::start(&egl, gallery.clone(), wake.clone())?;
    let source = Source {
        name: "plain".into(),
        text: "void mainImage(out vec4 color, in vec2 p) { color = bg; }".into(),
        path: None,
        builtin: true,
    };
    let stand_in = Rc::new(Compiled { shader: renderer.compile(&source)?, source, photo: None, cost: 0.1 });
    let (mut saved, damaged) = Saved::open(&options.state);
    if let Some(trying) = options.after_reset {
        saved.trying = trying;
    }
    if let Some(e) = &damaged {
        say!("{e}");
    }
    let (tell, battery) = channel();
    battery::watch(options.power_supply.clone(), tell, wake.clone());
    let mut app = App {
        compositor: bind(&globals, &qh, 6)?,
        layer_shell: bind(&globals, &qh, 4)?,
        viewporter: bind(&globals, &qh, 1)?,
        fractions: bind(&globals, &qh, 1).ok(),
        presentation: bind(&globals, &qh, 1).ok(),
        presentation_clock: 0,
        idle_notifier: bind(&globals, &qh, 1).ok(),
        cursors: bind(&globals, &qh, 1).ok(),
        seat: bind(&globals, &qh, 3).ok(),
        pointer: None,
        under_pointer: None,
        idle_notification: None,
        screens: vec![],
        look: Look::from(saved.theme.as_ref().unwrap_or(&Theme::default())),
        values: [("battery".into(), 100.0), ("charging".into(), 1.0)].into(),
        paused: saved.still.then(|| USER.to_string()).into_iter().collect(),
        battery: battery::read(&options.power_supply),
        idle: false,
        watcher: inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK).ok(),
        watched: BTreeSet::new(),
        good_since: None,
        error: damaged,
        quit: false,
        timing: VecDeque::new(),
        next_id: 0,
        pending: vec![],
        ready: HashMap::new(),
        broken: BTreeMap::new(),
        state: options.state,
        qh,
        egl,
        renderer,
        compiler,
        stand_in,
        saved,
    };
    for g in globals.contents().clone_list() {
        if g.interface == WlOutput::interface().name {
            app.add_screen(globals.registry(), g.name, g.version);
        }
    }
    app.watch_idle();

    let result = work(&mut app, &conn, &mut queue, wake, asks, &battery, &gallery);
    app.end(result.is_ok());
    if result.is_ok() {
        for i in 0..app.screens.len() {
            app.close_view(i);
        }
        let _ = conn.flush();
    }
    result
}

/// Until `quit` or a signal. An error means that it can't go on, mostly because the compositor is gone.
fn work(
    app: &mut App,
    conn: &Connection,
    queue: &mut EventQueue<App>,
    wake: &Wake,
    asks: &Receiver<Ask>,
    battery: &Receiver<Battery>,
    gallery: &Gallery,
) -> Result<(), String> {
    while !Wake::quitting() {
        queue.dispatch_pending(app).map_err(|e| e.to_string())?;
        while let Ok(done) = app.compiler.done.try_recv() {
            // After a reset neither a shader nor an error of it means anything.
            app.check(Ok(()))?;
            app.compiled(done);
        }
        while let Ok(battery) = battery.try_recv() {
            app.battery_changed(battery);
        }
        while let Ok(ask) = asks.try_recv() {
            app.answer(ask);
        }
        if app.quit {
            break;
        }
        app.collect_gpu_times();
        let next = app.draw_due(conn)?;
        conn.flush().map_err(|e| format!("Lost the compositor: {e}"))?;
        let Some(read) = queue.prepare_read() else { continue };
        let wait = next.map(|t| (t - now()).max(0)).map(|ns| Timespec { tv_sec: ns / 1_000_000_000, tv_nsec: ns % 1_000_000_000 });
        let wayland = read.connection_fd();
        let mut fds = vec![PollFd::new(&wayland, PollFlags::IN), PollFd::from_borrowed_fd(wake.fd(), PollFlags::IN)];
        fds.extend(app.watcher.as_ref().map(|w| PollFd::new(w, PollFlags::IN)));
        let first_fence = fds.len();
        fds.extend(app.screens.iter().filter_map(|s| s.view.as_ref()?.fence()).map(|f| PollFd::new(f, PollFlags::IN)));
        match poll(&mut fds, wait.as_ref()) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(e.to_string()),
        }
        let ready: Vec<bool> = fds.iter().map(|f| !f.revents().is_empty()).collect();
        drop(fds);
        if ready[0] {
            match read.read() {
                Ok(_) => {}
                Err(wayland_client::backend::WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(format!("Lost the compositor: {e}")),
            }
        } else {
            drop(read);
        }
        if ready[1] {
            wake.clear();
        }
        if app.watcher.is_some() && ready[2] {
            app.files_changed(gallery);
        }
        if ready[first_fence..].contains(&true) {
            app.go_on(&ready[first_fence..], conn)?;
        }
    }
    Ok(())
}

impl App {
    // ---------- monitors ----------

    pub fn add_screen(&mut self, registry: &WlRegistry, global: u32, version: u32) {
        let output: WlOutput = registry.bind(global, version.min(4), &self.qh, global);
        self.screens.push(Screen {
            global,
            output,
            name: format!("monitor-{global}"),
            mode: (0, 0, 0),
            turned: false,
            known: false,
            view: None,
        });
    }

    pub fn remove_screen(&mut self, global: u32) {
        let Some(i) = self.screens.iter().position(|s| s.global == global) else { return };
        self.close_view(i);
        let s = self.screens.remove(i);
        if s.output.version() >= 3 {
            s.output.release();
        }
        self.clean_up();
    }

    pub fn close_view(&mut self, i: usize) {
        if let Some(v) = self.screens[i].view.take() {
            v.close(&mut self.tools());
        }
    }

    fn open_view(&mut self, i: usize) {
        use wayland_protocols_wlr::layer_shell::v1::client::{
            zwlr_layer_shell_v1::Layer,
            zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity},
        };
        let (qh, screen) = (&self.qh, &self.screens[i]);
        let surface = self.compositor.create_surface(qh, ());
        // Nothing under the wallpaper needs drawing, and clicks go past it.
        let (all, none) = (self.compositor.create_region(qh, ()), self.compositor.create_region(qh, ()));
        all.add(0, 0, i32::MAX, i32::MAX);
        surface.set_opaque_region(Some(&all));
        surface.set_input_region(Some(&none));
        all.destroy();
        none.destroy();
        let namespace = format!("{NAME}-wallpaper");
        let layer: ZwlrLayerSurfaceV1 =
            self.layer_shell.get_layer_surface(&surface, Some(&screen.output), Layer::Background, namespace, qh, screen.global);
        layer.set_anchor(Anchor::all());
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let fraction = self.fractions.as_ref().map(|f| f.get_fractional_scale(&surface, qh, screen.global));
        let viewport = self.viewporter.get_viewport(&surface, qh, ());
        surface.commit();
        self.screens[i].view = Some(View::new(surface, layer, viewport, fraction));
    }

    pub fn view(&mut self, global: u32) -> Option<&mut View> {
        self.screens.iter_mut().find(|s| s.global == global)?.view.as_mut()
    }

    // ---------- what is on them ----------

    /// Brings every monitor in line with what is chosen. Compiles what is missing.
    pub fn refresh(&mut self) {
        for i in (0..self.screens.len()).filter(|&i| self.screens[i].known).collect::<Vec<_>>() {
            let Some(choice) = self.saved.wanted(&self.screens[i].name).cloned() else {
                self.close_view(i);
                continue;
            };
            let key = Key::from(&choice);
            if self.saved.trying.refuses(&choice.shader) && !self.broken.contains_key(&key) {
                let e = format!("“{}” took the wallpaper down twice, so it stays off. Choose it again for another try", choice.shader);
                self.fail(key.clone(), e);
            }
            let ready = self.ready.get(&key).cloned();
            if ready.is_none() && !self.broken.contains_key(&key) && !self.pending.iter().any(|p| p.key == key) {
                self.compile(key.clone(), &choice.params, None, None);
            }
            if self.screens[i].view.is_none() {
                self.open_view(i); // The compositor takes a moment as well.
            }
            let (compiled, params) = match ready {
                Some(c) => (c, choice.params),
                None if self.broken.contains_key(&key) || self.empty(i) && self.late() => (self.instead(), BTreeMap::new()),
                None => continue,
            };
            let old = self.screens[i].view.as_ref().and_then(|v| v.scene.as_ref());
            let same = old.is_some_and(|s| Rc::ptr_eq(&s.compiled, &compiled));
            if same && old.is_some_and(|s| s.params == params) {
                continue;
            }
            let (view, mut tools) = self.split(i);
            let Some(view) = view else { continue };
            // A slider has to follow the finger, so only another shader fades in.
            if !same {
                view.remember(&mut tools);
            }
            view.show(Scene { key, compiled, params });
            self.touchable(i);
        }
        self.clean_up();
    }

    fn empty(&self, i: usize) -> bool {
        self.screens[i].view.as_ref().is_some_and(|v| v.scene.is_none())
    }

    fn late(&self) -> bool {
        self.pending.iter().any(|p| now() - p.since > SOON)
    }

    /// One of our own wallpapers, light and always there. Nobody should find an empty screen because a file doesn't work any more.
    fn instead(&mut self) -> Rc<Compiled> {
        let (name, text) = INSTEAD;
        if self.stand_in.source.name != name && !self.saved.trying.refuses(name) {
            self.saved.trying.stand_in(name);
            self.good_since = None;
            let source = Source { name: name.into(), text: text.into(), path: None, builtin: true };
            match self.renderer.compile(&source) {
                Ok(shader) => self.stand_in = Rc::new(Compiled { shader, source, photo: None, cost: 1.0 }),
                Err(e) => say!("{e}"),
            }
        }
        self.stand_in.clone()
    }

    /// Pointer input only for shaders that have a use for it. For all others clicks go past the wallpaper, to what the compositor makes of them.
    fn touchable(&mut self, i: usize) {
        let can = self.cursors.is_some();
        let Some(v) = &mut self.screens[i].view else { return };
        let wants = can && v.scene.as_ref().is_some_and(|s| s.compiled.shader.uses_pointer);
        if std::mem::replace(&mut v.touchable, wants) != wants {
            let region = self.compositor.create_region(&self.qh, ());
            if wants {
                region.add(0, 0, i32::MAX, i32::MAX);
            }
            v.surface.set_input_region(Some(&region));
            region.destroy();
        }
    }

    fn compile(
        &mut self,
        key: Key,
        params: &BTreeMap<String, f32>,
        reply: Option<SyncSender<Response>>,
        choice: Option<(Option<String>, Choice)>,
    ) {
        self.next_id += 1;
        let pixels = |s: &Screen| (s.mode.0.max(64) as u32, s.mode.1.max(64) as u32);
        let size = self.screens.iter().map(pixels).max_by_key(|s| s.0 as u64 * s.1 as u64).unwrap_or((1920, 1080));
        // If this shader takes the process or the graphics card down, the next start knows.
        if self.saved.trying.count(&key.shader) {
            self.save();
        }
        self.good_since = None;
        self.compiler.ask(Job { id: self.next_id, key: key.clone(), params: params.clone(), look: self.look.clone(), size });
        self.pending.push(Pending { id: self.next_id, key, reply, choice, since: now() });
    }

    fn compiled(&mut self, done: Done) {
        let Some(i) = self.pending.iter().position(|p| p.id == done.id) else { return };
        let Pending { key, reply, choice, .. } = self.pending.remove(i);
        let mut answer = server::done("");
        match done.result {
            Ok(compiled) => {
                self.broken.remove(&key);
                self.error = None;
                if let Some(path) = &compiled.source.path {
                    self.watch_folder(&path.clone());
                }
                if !compiled.shader.header.problems.is_empty() {
                    let lines = compiled.shader.header.problems.iter().map(|(line, p)| format!("{}:{line}: {p}", compiled.source.name));
                    let text = lines.collect::<Vec<_>>().join("\n");
                    answer = server::done(text.clone());
                    self.error = Some(text);
                }
                self.ready.insert(key.clone(), Rc::new(compiled));
                if let Some((output, choice)) = choice {
                    self.choose(output, choice);
                }
                self.refresh();
            }
            Err(e) => {
                say!("{e}");
                // The same shader may be at work with another photo, and that one hasn't shown yet what it does.
                let same = |k: &Key| k.shader == key.shader;
                if !self.pending.iter().any(|p| same(&p.key)) && !self.ready.keys().any(same) && self.saved.trying.answered(&key.shader) {
                    self.save();
                }
                answer = failed(&e);
                // What is on the monitors stays there. Only at the start there is nothing yet.
                if choice.is_none() && !self.ready.contains_key(&key) {
                    self.fail(key, e);
                    self.refresh();
                } else {
                    self.error = Some(e);
                }
            }
        }
        if let Some(reply) = reply {
            let _ = reply.try_send(answer);
        }
    }

    fn fail(&mut self, key: Key, e: String) {
        self.error = Some(e.clone());
        self.broken.insert(key, e);
    }

    fn choose(&mut self, output: Option<String>, choice: Choice) {
        match output {
            Some(o) => drop(self.saved.monitors.insert(o, choice)),
            None => {
                self.saved.monitors.clear();
                self.saved.all = Some(choice);
            }
        }
        self.save();
    }

    fn save(&mut self) {
        if let Err(e) = self.saved.save(&self.state) {
            self.error = Some(e);
        }
    }

    /// Frees what nobody shows any more.
    fn clean_up(&mut self) {
        let shown: BTreeSet<Key> = self.screens.iter().filter_map(|s| Some(s.view.as_ref()?.scene.as_ref()?.key.clone())).collect();
        for key in self.ready.keys().filter(|k| !shown.contains(k)).cloned().collect::<Vec<_>>() {
            if let Some(Ok(c)) = self.ready.remove(&key).map(Rc::try_unwrap) {
                self.renderer.delete(c.shader);
                c.photo.into_iter().for_each(|p| self.renderer.delete_photo(p));
            }
        }
    }

    // ---------- messages ----------

    fn answer(&mut self, ask: Ask) {
        let response = match ask.message {
            Wallpaper::Pause { why } => {
                self.keep_still(&why, true);
                // Reasons come from other programs of ours. A few are enough.
                if self.paused.len() < 16 {
                    self.paused.insert(why);
                }
                done("")
            }
            Wallpaper::Resume { why } => {
                self.keep_still(&why, false);
                self.paused.remove(&why);
                done("")
            }
            Wallpaper::Power { power } => {
                let idle = power.idle != self.saved.power.idle;
                self.saved.power = power;
                self.save();
                if idle {
                    self.watch_idle();
                }
                done("")
            }
            Wallpaper::Theme { theme } => {
                self.saved.theme = Some(theme.clone());
                self.save();
                let look = Look::from(&theme);
                if look != self.look {
                    self.remember();
                    self.look = look;
                }
                done("")
            }
            Wallpaper::Values { values } => {
                // Those of plugins have a dot. The battery is our own.
                let gone = self.values.keys().filter(|name| name.contains('.') && !values.contains_key(*name)).cloned().collect();
                self.new_values(values, gone);
                done("")
            }
            Wallpaper::Status => done(self.status()),
            Wallpaper::Quit => {
                self.quit = true;
                done("")
            }
            Wallpaper::Set { output, shader, params, photo } => {
                let names: Vec<&str> = self.screens.iter().map(|s| s.name.as_str()).collect();
                if let Some(o) = output.as_deref().filter(|o| !names.contains(o) && !self.saved.monitors.contains_key(*o)) {
                    let e = failed(&format!("There is no monitor called “{o}”, only {}", names.join(", ")));
                    let _ = ask.reply.try_send(e);
                    return;
                }
                let choice = Choice { shader, params, photo };
                let key = Key::from(&choice);
                if choice.off() || self.ready.contains_key(&key) {
                    self.choose(output, choice);
                    self.refresh();
                    done("")
                } else {
                    // The user wants to see it, whatever happened before.
                    self.saved.trying.afresh(&key.shader);
                    // Nor would anything else ever switch the one that stands in on again: nobody chooses it by its name.
                    if self.saved.trying.refuses(INSTEAD.0) {
                        self.saved.trying.afresh(INSTEAD.0);
                    }
                    self.compile(key, &choice.params.clone(), Some(ask.reply), Some((output, choice)));
                    return;
                }
            }
        };
        let _ = ask.reply.try_send(response);
    }

    /// What the user wants stays so after the next start, other reasons don't.
    fn keep_still(&mut self, why: &str, still: bool) {
        if why == USER && self.saved.still != still {
            self.saved.still = still;
            self.save();
        }
    }

    /// Fades from the picture as it is to the one with whatever is changed next.
    fn remember(&mut self) {
        for i in 0..self.screens.len() {
            let (view, mut tools) = self.split(i);
            if let Some(v) = view {
                v.remember(&mut tools);
                v.changed();
            }
        }
    }

    fn new_values(&mut self, values: BTreeMap<String, f32>, gone: Vec<String>) {
        let new = values.iter().filter(|(k, v)| v.is_finite() && self.values.get(*k) != Some(*v)).map(|(k, _)| k.clone());
        let changed: Vec<String> = new.chain(gone.iter().cloned()).collect();
        let rules = self.rules();
        for i in 0..self.screens.len() {
            let (view, mut tools) = self.split(i);
            let follows = |s: &Scene| changed.iter().any(|name| s.compiled.shader.follows(name, &s.params));
            if let Some(v) = view.filter(|v| v.scene.as_ref().is_some_and(follows)) {
                // Before they change: the picture as it was still needs the old ones.
                v.number(&mut tools, rules);
            }
        }
        self.values.retain(|name, _| !gone.contains(name));
        self.values.extend(values.into_iter().filter(|(_, v)| v.is_finite()).take(1000));
    }

    fn battery_changed(&mut self, battery: Battery) {
        self.battery = battery;
        let charging = !battery.discharging as u8 as f32;
        self.new_values([("battery".to_string(), battery.percent.unwrap_or(100.0)), ("charging".to_string(), charging)].into(), vec![]);
    }

    // ---------- files ----------

    fn watch_folder(&mut self, file: &Path) {
        let Some(folder) = file.parent().map(PathBuf::from) else { return };
        // Editors write a new file and give it the old name, so the folder is watched and not the file.
        let flags = inotify::WatchFlags::CLOSE_WRITE | inotify::WatchFlags::MOVED_TO;
        if let Some(w) = self.watcher.as_ref().filter(|_| !self.watched.contains(&folder))
            && inotify::add_watch(w, &folder, flags).is_ok()
        {
            self.watched.insert(folder);
        }
    }

    fn files_changed(&mut self, gallery: &Gallery) {
        if let Some(w) = &self.watcher {
            let mut buffer = [MaybeUninit::uninit(); 4096];
            let mut events = inotify::Reader::new(w.as_fd(), &mut buffer);
            while events.next().is_ok() {}
        }
        let mut again = vec![];
        for (key, compiled) in &self.ready {
            // Half-written files don't compile, and then the next event brings the rest.
            if compiled.source.path.is_some() && gallery.find(&key.shader).is_ok_and(|s| s.text != compiled.source.text) {
                again.push(key.clone());
            }
        }
        for key in again.into_iter().filter(|k| !self.pending.iter().any(|p| p.key == *k)).collect::<Vec<_>>() {
            let params =
                self.screens.iter().filter_map(|s| s.view.as_ref()?.scene.as_ref()).find(|s| s.key == key).map(|s| s.params.clone());
            self.compile(key, &params.unwrap_or_default(), None, None);
        }
    }

    // ---------- drawing ----------

    fn tools(&mut self) -> Tools<'_> {
        Tools { egl: &self.egl, renderer: &mut self.renderer, timing: &mut self.timing, look: &self.look, values: &self.values }
    }

    /// One monitor's view and what it needs to draw.
    fn split(&mut self, i: usize) -> (Option<&mut View>, Tools<'_>) {
        let tools =
            Tools { egl: &self.egl, renderer: &mut self.renderer, timing: &mut self.timing, look: &self.look, values: &self.values };
        (self.screens[i].view.as_mut(), tools)
    }

    fn rules(&self) -> Rules {
        let (power, on_battery) = (&self.saved.power, self.battery.discharging);
        let max_fps = (power.max_fps as f64).clamp(1.0, 1000.0);
        Rules {
            moves: self.paused.is_empty() && !self.idle && !(on_battery && power.battery == OnBattery::Still),
            refresh: self.paused.is_empty() && !self.idle,
            max_fps: if on_battery && power.battery == OnBattery::Slow { max_fps.min(SLOW) } else { max_fps },
        }
    }

    fn collect_gpu_times(&mut self) {
        let max_fps = self.rules().max_fps;
        for time in self.renderer.gpu_times() {
            let (global, last) = self.timing.pop_front().unwrap_or((0, true));
            let mut message = None;
            if let (Some(time), Some(v)) = (time, self.view(global)) {
                let asked = v.asked(max_fps);
                if let Some(cost) = v.timed(time.as_secs_f64() * 1000.0, last)
                    && v.governor.frame(now(), cost, asked)
                {
                    let name = v.scene.as_ref().map_or("", |s| &s.compiled.shader.name);
                    message = Some(if v.governor.stopped() {
                        format!("{name} is too slow for this computer, so it is a still picture now")
                    } else {
                        format!(
                            "{name} is slowed down to {:.0} pictures a second at {:.0}% size",
                            v.governor.fps(asked),
                            v.governor.scale() * 100.0
                        )
                    });
                }
            }
            if let Some(m) = message {
                say!("{m}");
            }
        }
    }

    /// Draws every monitor whose time has come. Returns when the next one is due.
    fn draw_due(&mut self, conn: &Connection) -> Result<Option<Ns>, String> {
        let rules = self.rules();
        let mut soonest: Option<Ns> = None;
        let mut soon = |at: Ns| soonest = Some(soonest.map_or(at, |s| s.min(at)));
        if let Some(first) = self.pending.iter().map(|p| p.since).min().filter(|_| (0..self.screens.len()).any(|i| self.empty(i))) {
            if self.late() { self.refresh() } else { soon(first + SOON + MS) }
        }
        for i in 0..self.screens.len() {
            let screen = &mut self.screens[i];
            let (global, mode, turned) = (screen.global, screen.mode, screen.turned);
            let Some(v) = &mut screen.view else { continue };
            let refresh = if mode.2 > 0 { 1_000_000_000_000 / mode.2 as Ns } else { 0 };
            if v.governor.stopped() {
                let asked = v.asked(rules.max_fps);
                v.governor.retry(now(), asked);
                soon(now() + 10_000 * MS);
            }
            match v.next(rules, refresh) {
                Next::At(t) if t <= now() => {
                    let (Some(v), mut tools) = self.split(i) else { continue };
                    let shown = v.start(&mut tools, global, rules, if turned { mode.1 } else { mode.0 });
                    let shown = self.check(shown)?;
                    if shown {
                        self.show(i, conn)?;
                    }
                    // A batch without a fence is finished already. Otherwise the next frame has its own time.
                    let v = self.screens[i].view.as_mut();
                    match v.map(|v| (v.next(rules, refresh), v.fence().is_some())) {
                        Some((Next::At(t), _)) => soon(t),
                        Some((Next::Batch, false)) => soon(0),
                        _ => {}
                    }
                }
                Next::At(t) => soon(t),
                Next::Batch if v.fence().is_none() => {
                    self.go_on(&[], conn)?;
                    soon(0);
                }
                Next::Batch | Next::Nothing => {}
            }
        }
        // The first good seconds of a new shader are over. They begin with a picture: before it nothing is proven, and nobody has to wait.
        if self.pending.is_empty() && self.screens.iter().any(|s| s.view.as_ref().is_some_and(|v| v.seq() > 0)) {
            let since = *self.good_since.get_or_insert_with(now);
            let views = || self.screens.iter().filter_map(|s| s.view.as_ref());
            let drawn = |shader: &str| {
                let times = views().filter(|v| shown(v, &self.stand_in).is_some_and(|s| s.drawn() == shader)).map(|v| v.drawn);
                Duration::from_nanos(times.max().unwrap_or(0) as u64)
            };
            let forgotten = self.saved.trying.ran(Duration::from_nanos((now() - since) as u64), drawn);
            if let Some(time) = self.saved.trying.next() {
                soon(since + time.as_nanos() as Ns + MS);
            }
            if forgotten {
                self.save();
            }
        }
        Ok(soonest)
    }

    /// Goes on with the monitors whose batch is finished: all that have no fence, and of the others those marked in `ready`.
    fn go_on(&mut self, ready: &[bool], conn: &Connection) -> Result<(), String> {
        let mut fences = ready.iter();
        for i in 0..self.screens.len() {
            let global = self.screens[i].global;
            let (Some(v), mut tools) = self.split(i) else { continue };
            if v.fence().is_some() && fences.next() != Some(&true) {
                continue;
            }
            let shown = v.go_on(&mut tools, global);
            if self.check(shown)? {
                self.show(i, conn)?;
            }
        }
        Ok(())
    }

    fn show(&mut self, i: usize, conn: &Connection) -> Result<(), String> {
        let global = self.screens[i].global;
        let Some(v) = &self.screens[i].view else { return Ok(()) };
        v.surface.frame(&self.qh, (global, v.seq()));
        if let Some(p) = &self.presentation {
            p.feedback(&v.surface, &self.qh, global);
        }
        let swapped = v.swap(&self.egl);
        self.check(swapped)?;
        let _ = conn.flush();
        Ok(())
    }

    /// After a reset of the graphics card nothing works any more, so the process starts afresh.
    fn check<T>(&mut self, result: Result<T, String>) -> Result<T, String> {
        if !self.egl.lost() {
            return result;
        }
        if !self.count_reset() {
            say!("The graphics card was reset without any shader, so the wallpaper ends");
            std::process::exit(client::NOT_BACK)
        }
        say!("The graphics card was reset, starting again");
        std::thread::sleep(Duration::from_secs(1));
        let e = again::start(&self.saved.trying);
        say!("The wallpaper couldn't start again: {e}");
        std::process::exit(client::NOT_BACK)
    }

    /// False: there is only the plain colour, so no shader can have done it.
    fn count_reset(&mut self) -> bool {
        // The others wait until the compiler has finished this one.
        let compiling = self.pending.first().map(|p| p.key.shader.as_str());
        let on: Vec<Shown> = self.screens.iter().filter_map(|s| shown(s.view.as_ref()?, &self.stand_in)).collect();
        let counted = self.saved.trying.reset(compiling, &on);
        if counted {
            self.save();
        }
        counted
    }

    // ---------- the rest ----------

    pub fn watch_idle(&mut self) {
        if let Some(n) = self.idle_notification.take() {
            n.destroy();
        }
        self.idle = false;
        let seconds = self.saved.power.idle;
        if let Some((notifier, seat)) = self.idle_notifier.as_ref().zip(self.seat.as_ref()).filter(|_| seconds > 0) {
            self.idle_notification = Some(notifier.get_idle_notification(seconds.saturating_mul(1000), seat, &self.qh, ()));
        }
    }

    /// The end, by a signal or `quit` if it is `clean`. Otherwise the compositor is gone, mostly because the user logs out. But it may also
    /// be that it didn't survive a reset of the graphics card.
    fn end(&mut self, clean: bool) {
        if !clean && self.egl.lost() {
            self.count_reset();
            return;
        }
        let forgotten = if clean { self.saved.trying.end() } else { self.saved.trying.lost() };
        if forgotten {
            self.save();
        }
    }

    fn status(&mut self) -> String {
        self.collect_gpu_times();
        let rules = self.rules();
        let screens: Vec<_> = self.screens.iter().map(|s| {
            let mut out = json!({ "output": s.name, "width": s.mode.0, "height": s.mode.1, "refresh": s.mode.2 as f64 / 1000.0 });
            if let Some(v) = &s.view {
                let scene = v.scene.as_ref();
                let on = shown(v, &self.stand_in);
                let mut gpu = v.stats.gpu_ms.clone();
                gpu.sort_by(f64::total_cmp);
                let mut gaps: Vec<f64> = v.stats.presents.windows(2).map(|w| (w[1] - w[0]) as f64 / 1e6).collect();
                gaps.sort_by(f64::total_cmp);
                let at = |all: &[f64], p: usize| all.get(all.len().saturating_sub(1) * p / 100).copied();
                let more = json!({
                    "shader": on.map(|s| s.chosen), "params": scene.map(|s| &s.params), "animated": scene.is_some_and(|s| s.compiled.shader.animated),
                    "instead": on.is_some_and(|s| s.stand_in.is_some()), "logical": [v.logical.0, v.logical.1],
                    "scale": v.scale.unwrap_or(0) as f64 / 120.0, "buffer": [v.buffer.0, v.buffer.1], "fps": v.governor.fps(v.asked(rules.max_fps)),
                    "size": v.governor.scale(), "stopped": v.governor.stopped(), "time": v.clock, "frames": v.stats.draws, "presented": v.stats.presents.len(),
                    "discarded": v.stats.discarded, "seconds": (now() - v.stats.since) as f64 / 1e9, "gpu_ms": at(&gpu, 50), "gpu_ms_95": at(&gpu, 95),
                    "gap_ms": [at(&gaps, 5), at(&gaps, 50), at(&gaps, 95), at(&gaps, 100)], "waiting": v.waiting.is_some(), "pointer": v.touchable,
                });
                out.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            }
            out
        }).collect();
        for v in self.screens.iter_mut().filter_map(|s| s.view.as_mut()) {
            v.stats = crate::view::Stats { since: now(), ..Default::default() };
        }
        json!({
            "pid": std::process::id(), "program": std::env::current_exe().ok(), "driver": self.renderer.driver(), "paused": self.paused, "idle": self.idle, "on_battery": self.battery.discharging,
            "moves": rules.moves, "error": self.error, "screens": screens,
        }).to_string()
    }
}
