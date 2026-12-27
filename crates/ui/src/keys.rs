//! The first keys. A window needs tens of milliseconds to appear, and what is typed meanwhile would go to the program below. So a small
//! Wayland client on a thread of its own takes the keyboard the moment the launcher is asked for, with an empty surface that needs no
//! graphics, and hands over what it hears. The window takes the keyboard from it. The same surface then stays below the window, over every
//! screen, to notice a click outside.
use gpui_kit::{Keystroke, Modifiers};
use launcher_core::NAME;
use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_keyboard::{self, WlKeyboard},
        wl_output::WlOutput,
        wl_pointer::{self, WlPointer},
        wl_registry::{self, WlRegistry},
        wl_seat::{self, WlSeat},
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
        wl_touch::{self, WlTouch},
    },
};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1::ZxdgOutputManagerV1,
    zxdg_output_v1::{self, ZxdgOutputV1},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};
use xkbcommon::xkb;

/// A window that hangs would hold the keyboard for good, and our surface every click. So while it is shown, it has to answer from time to
/// time, and once more when it is hidden. If it doesn't, the program ends, which gives everything back, and the next start is a fresh one.
const ASK: Duration = Duration::from_secs(1);
const LIMIT: Duration = Duration::from_secs(6);
/// Nothing can answer while the first window loads the graphics, and without a graphics card that takes long.
const LIMIT_FIRST: Duration = Duration::from_secs(30);
/// If no window has taken the keyboard after this time, something is wrong and the user gets it back. The first window also loads the
/// graphics, which took 2.5 seconds on a busy computer.
const PATIENCE: Duration = Duration::from_secs(5);
const PATIENCE_FIRST: Duration = Duration::from_secs(15);
/// How long the window waits for our surface, which usually takes one or two milliseconds.
const FIRST: Duration = Duration::from_millis(100);
/// What the compositor sends to say which key is which.
fn keymap(context: &xkb::Context, fd: OwnedFd, size: u32) -> Option<xkb::Keymap> {
    // Read, not mapped: the compositor may take the file away.
    let mut text = vec![0; size as usize];
    std::fs::File::from(fd).read_exact_at(&mut text, 0).ok()?;
    let end = text.iter().position(|b| *b == 0).unwrap_or(text.len());
    text.truncate(end);
    let text = String::from_utf8(text).ok()?;
    xkb::Keymap::new_from_string(context, text, xkb::KEYMAP_FORMAT_TEXT_V1, xkb::KEYMAP_COMPILE_NO_FLAGS)
}

/// With the time it belongs to, see `wanted.rs`.
pub enum Found {
    Key(u32, Keystroke),
    /// From `launcher show <text>`, while keys came this way too: it has its place among them.
    Text(u32, String),
    /// A click beside the window, or no window came.
    Outside(u32),
    /// To be answered with `Keys::answer`.
    StillThere,
}

enum Order {
    /// With whether the window only moves, who waits for it, and whether somebody was first: this thread, or the window that opens without it.
    Grab(u32, bool, mpsc::Sender<()>, Arc<AtomicBool>),
    Settle(u32, mpsc::Sender<()>),
    Release(u32),
    Hears(u32, mpsc::Sender<bool>),
    Ready(mpsc::SyncSender<()>),
    Warm,
}

/// The other end of the thread. Orders are carried out one after the other, and each says which time it is about (`wanted.rs`): the window and
/// the thread that shows and hides it give them side by side, so the one of an older time may come last.
#[derive(Clone)]
pub struct Keys {
    orders: mpsc::Sender<Order>,
    wake: Arc<OwnedFd>,
    screens: Arc<Mutex<Vec<(i32, i32)>>>,
    answered: Arc<AtomicBool>,
    /// What is typed comes to us, as far as we know.
    hears: Arc<AtomicBool>,
}

impl Keys {
    /// None when the compositor lacks what it takes. The window then has to do without.
    pub fn start(found: impl Fn(Found) + Send + 'static) -> Option<Keys> {
        let (orders, todo) = mpsc::channel();
        let wake = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).ok()?);
        let keys = Keys { orders, wake, screens: Arc::default(), answered: Arc::default(), hears: Arc::default() };
        let (own, (ready, wait)) = (keys.clone(), mpsc::channel());
        let run = move || {
            let Some((mut state, queue)) = State::new(Box::new(found), &own) else { return };
            let _ = ready.send(());
            // Ends with the connection, and that with the compositor.
            let _ = state.run(queue, &todo, &own.wake);
        };
        std::thread::Builder::new().name("keys".into()).spawn(run).ok()?;
        wait.recv().ok().map(|()| keys)
    }

    fn order(&self, order: Order) {
        let _ = self.orders.send(order);
        let _ = rustix::io::write(&*self.wake, &1u64.to_ne_bytes());
    }

    /// When this returns, the compositor shows our surface, and only then may a window open: of two surfaces the later one lies above, and ours
    /// would get every click that is meant for the window. If it takes too long, the window has to do without. `moved`: the window is there or on its
    /// way, and comes in another place.
    pub fn grab(&self, turn: u32, moved: bool) {
        let ((done, wait), taken) = (mpsc::channel(), Arc::<AtomicBool>::default());
        self.order(Order::Grab(turn, moved, done, taken.clone()));
        let late = |time| wait.recv_timeout(time).is_err();
        // A surface that comes after the window would also take the keyboard from it. So once it is on its way, it is worth a longer wait.
        if late(FIRST) && (!taken.swap(true, Relaxed) || late(4 * FIRST)) {
            launcher_core::complain(
                "the window opens without waiting any longer for the keyboard. A click beside it won't hide it this time",
            );
        }
    }

    /// The window is there. When this returns, all keys from before have been handed over, and the window has the keyboard alone.
    pub fn settle(&self, turn: u32) {
        let (done, wait) = mpsc::channel();
        self.order(Order::Settle(turn, done));
        let _ = wait.recv_timeout(Duration::from_millis(200));
    }

    /// Whether what is typed now still comes to us, and not to the window. If so, all keys from before have been handed over when this returns. It waits
    /// only while a window opens, and not for long: with no answer in time, it is no.
    pub fn hears(&self, turn: u32) -> bool {
        if !self.hears.load(Relaxed) {
            return false;
        }
        let (done, wait) = mpsc::channel();
        self.order(Order::Hears(turn, done));
        wait.recv_timeout(Duration::from_millis(200)).unwrap_or(false)
    }

    pub fn answer(&self) {
        self.answered.store(true, Relaxed);
    }

    pub fn release(&self, turn: u32) {
        self.order(Order::Release(turn));
    }

    /// Answers as soon as what is typed comes to us, or at once when nothing is to be shown.
    pub fn ready(&self, done: mpsc::SyncSender<()>) {
        self.order(Order::Ready(done));
    }

    /// The graphics are loaded: from now on a window comes quickly, or something is wrong.
    pub fn warm(&self) {
        self.order(Order::Warm);
    }

    /// Width and height of every screen, as windows see them.
    pub fn screens(&self) -> Vec<(i32, i32)> {
        self.screens.lock().unwrap().iter().copied().filter(|s| s.0 > 0 && s.1 > 0).collect()
    }
}

struct State {
    connection: Connection,
    handle: QueueHandle<State>,
    found: Box<dyn Fn(Found)>,
    compositor: WlCompositor,
    layers: ZwlrLayerShellV1,
    /// One pixel without color, stretched over the whole screen.
    buffer: WlBuffer,
    viewporter: Option<WpViewporter>,
    shapes: Option<WpCursorShapeManagerV1>,
    output_info: Option<ZxdgOutputManagerV1>,
    keyboard: Option<WlKeyboard>,
    pointer: Option<(WlPointer, Option<WpCursorShapeDeviceV1>)>,
    touch: Option<WlTouch>,
    outputs: Vec<Output>,
    screens: Arc<Mutex<Vec<(i32, i32)>>>,
    covers: Vec<Cover>,
    /// The time they belong to.
    turn: u32,
    /// The compositor has given us the keyboard, and who waits for that.
    got: bool,
    /// We have asked for it, and nobody has taken it from us since.
    hears: Arc<AtomicBool>,
    waiting: Vec<mpsc::SyncSender<()>>,
    /// Since when we have the keyboard, until the window has it.
    since: Option<Instant>,
    patience: Duration,
    /// When the window should next be asked whether it still works, while it is shown.
    shown: Option<Instant>,
    /// When it was asked and hasn't answered since.
    asked: Option<Instant>,
    answered: Arc<AtomicBool>,
    context: xkb::Context,
    layout: Option<xkb::State>,
    /// Read from a big file, so only when the first key comes.
    compose: Option<Option<xkb::compose::State>>,
}

struct Output {
    name: u32,
    output: WlOutput,
    info: Option<ZxdgOutputV1>,
    size: (i32, i32),
}

struct Cover {
    output: Option<u32>,
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: Option<WpViewport>,
    /// The compositor has said how large it is, and got its pixel.
    there: bool,
}

fn compose(context: &xkb::Context) -> Option<xkb::compose::State> {
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"].iter().filter_map(std::env::var_os).find(|v| !v.is_empty()).unwrap_or("C".into());
    let table = xkb::compose::Table::new_from_locale(context, &locale, xkb::compose::COMPILE_NO_FLAGS).ok()?;
    Some(xkb::compose::State::new(&table, xkb::compose::STATE_NO_FLAGS))
}

impl State {
    fn new(found: Box<dyn Fn(Found)>, keys: &Keys) -> Option<(State, EventQueue<State>)> {
        let connection = Connection::connect_to_env().ok()?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection).ok()?;
        let handle = queue.handle();
        let shm: WlShm = globals.bind(&handle, 1..=1, ()).ok()?;
        let memory = rustix::fs::memfd_create("pixel", rustix::fs::MemfdFlags::CLOEXEC).ok()?;
        rustix::fs::ftruncate(&memory, 4).ok()?;
        let pool = shm.create_pool(memory.as_fd(), 4, &handle, ());
        let buffer = pool.create_buffer(0, 1, 1, 4, wl_shm::Format::Argb8888, &handle, ());
        pool.destroy();
        let _seat: WlSeat = globals.bind(&handle, 1..=5, ()).ok()?;
        let mut state = State {
            found,
            compositor: globals.bind(&handle, 1..=5, ()).ok()?,
            layers: globals.bind(&handle, 1..=4, ()).ok()?,
            buffer,
            viewporter: globals.bind(&handle, 1..=1, ()).ok(),
            shapes: globals.bind(&handle, 1..=1, ()).ok(),
            output_info: globals.bind(&handle, 1..=3, ()).ok(),
            keyboard: None,
            pointer: None,
            touch: None,
            outputs: vec![],
            screens: keys.screens.clone(),
            covers: vec![],
            turn: 0,
            got: false,
            hears: keys.hears.clone(),
            waiting: vec![],
            since: None,
            patience: PATIENCE_FIRST,
            shown: None,
            asked: None,
            answered: keys.answered.clone(),
            context: xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
            layout: None,
            compose: None,
            connection,
            handle,
        };
        for global in globals.contents().clone_list() {
            if global.interface == WlOutput::interface().name {
                state.plugged(globals.registry(), global.name, global.version);
            }
        }
        queue.roundtrip(&mut state).ok()?;
        Some((state, queue))
    }

    fn run(&mut self, mut queue: EventQueue<State>, todo: &mpsc::Receiver<Order>, wake: &OwnedFd) -> Option<()> {
        loop {
            queue.dispatch_pending(self).ok()?;
            while let Ok(order) = todo.try_recv() {
                match order {
                    Order::Grab(turn, moved, done, taken) => {
                        if !taken.swap(true, Relaxed) {
                            if moved {
                                queue.roundtrip(self).ok()?; // Whether we still have the keyboard.
                            }
                            self.grab(turn, moved);
                            let began = Instant::now();
                            while self.covers.iter().any(|c| !c.there) && began.elapsed() < 3 * FIRST {
                                queue.roundtrip(self).ok()?;
                            }
                            let there = self.covers.iter().all(|c| c.there);
                            queue.roundtrip(self).ok()?; // Now it has read the answer too, and shows them.
                            if !there || done.send(()).is_err() {
                                self.release();
                                self.shown = None;
                            }
                        }
                    }
                    Order::Release(turn) if turn < self.turn => {}
                    Order::Release(_) => {
                        self.release();
                        if self.shown.take().is_some() && self.asked.is_none() {
                            self.ask();
                        }
                    }
                    Order::Hears(turn, done) => {
                        queue.roundtrip(self).ok()?;
                        let _ = done.send(turn == self.turn && self.hears.load(Relaxed));
                    }
                    Order::Ready(done) => self.waiting.push(done),
                    Order::Warm => self.patience = PATIENCE,
                    Order::Settle(turn, done) => {
                        // Everything the compositor sent us before it gave the keyboard to the window.
                        queue.roundtrip(self).ok()?;
                        if turn == self.turn && self.since.take().is_some() {
                            self.hears.store(false, Relaxed);
                            self.patience = PATIENCE;
                            for cover in &self.covers {
                                cover.layer.set_keyboard_interactivity(KeyboardInteractivity::None);
                                cover.surface.commit();
                            }
                            queue.roundtrip(self).ok()?;
                        }
                        let _ = done.send(());
                    }
                }
            }
            if self.got || self.since.is_none() {
                for done in self.waiting.drain(..) {
                    let _ = done.try_send(());
                }
            }
            if self.since.is_some_and(|s| s.elapsed() > self.patience) {
                crate::trace("no window came");
                self.release();
                (self.found)(Found::Outside(self.turn));
            }
            if self.answered.swap(false, Relaxed) {
                self.asked = None;
            }
            if self.asked.is_some_and(|a| a.elapsed() > if self.patience == PATIENCE { LIMIT } else { LIMIT_FIRST }) {
                launcher_core::complain("the window hangs, so the program ends to give the keyboard back");
                crate::folded::mark();
                crate::leave(1);
            }
            if self.asked.is_none() && self.shown.is_some_and(|at| at <= Instant::now()) {
                self.shown = Some(Instant::now() + ASK);
                self.ask();
            }
            self.connection.flush().ok()?;
            let Some(reading) = queue.prepare_read() else { continue };
            let soon = if self.since.is_some() { ASK / 4 } else { ASK };
            let left = self.shown.or(self.asked).map(|_| Timespec { tv_sec: soon.as_secs() as i64, tv_nsec: soon.subsec_nanos() as i64 });
            let server = reading.connection_fd();
            let mut fds = [PollFd::new(&server, PollFlags::IN), PollFd::new(wake, PollFlags::IN)];
            match poll(&mut fds, left.as_ref()) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(_) => return None,
            }
            let (events, orders) = (!fds[0].revents().is_empty(), !fds[1].revents().is_empty());
            if events {
                match reading.read() {
                    Ok(_) => {}
                    Err(wayland_client::backend::WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(_) => return None,
                }
            }
            if orders {
                let _ = rustix::io::read(wake, &mut [0; 8]);
            }
        }
    }

    fn ask(&mut self) {
        (self.found)(Found::StillThere);
        self.asked = Some(Instant::now());
    }

    fn grab(&mut self, turn: u32, moved: bool) {
        // Between our surface and a new one the program below would hear the keys. After hiding that is right, on the way to another place it isn't.
        let keep = moved && self.since.is_some() && self.hears.load(Relaxed) && !self.covers.is_empty();
        if !keep {
            self.release(); // Those of an older time, if nobody has said so yet.
        }
        self.turn = turn;
        crate::trace(&format!("grab {turn}"));
        let now = Instant::now();
        (self.since, self.shown) = (Some(now), Some(now + ASK));
        if keep {
            return;
        }
        self.got = false;
        self.hears.store(true, Relaxed);
        let outputs: Vec<_> = self.outputs.iter().map(|o| (Some(o.name), Some(o.output.clone()))).collect();
        let outputs = if outputs.is_empty() || self.viewporter.is_none() { vec![(None, None)] } else { outputs };
        for (i, (name, output)) in outputs.into_iter().enumerate() {
            let surface = self.compositor.create_surface(&self.handle, ());
            let layer = self.layers.get_layer_surface(&surface, output.as_ref(), Layer::Overlay, format!("{NAME}-keys"), &self.handle, ());
            let viewport = self.viewporter.as_ref().map(|v| v.get_viewport(&surface, &self.handle, ()));
            if viewport.is_some() {
                layer.set_anchor(Anchor::all());
                layer.set_exclusive_zone(-1);
            } else {
                layer.set_size(1, 1);
            }
            layer.set_keyboard_interactivity(if i == 0 { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None });
            surface.commit();
            self.covers.push(Cover { output: name, surface, layer, viewport, there: false });
        }
    }

    fn release(&mut self) {
        self.since = None;
        self.hears.store(false, Relaxed);
        self.covers.drain(..).for_each(Cover::remove);
        if let Some(Some(c)) = &mut self.compose {
            c.reset();
        }
    }

    fn plugged(&mut self, registry: &WlRegistry, name: u32, version: u32) {
        let output: WlOutput = registry.bind(name, version.min(3), &self.handle, ());
        let info = self.output_info.as_ref().map(|i| i.get_xdg_output(&output, &self.handle, name));
        self.outputs.push(Output { name, output, info, size: (0, 0) });
    }

    fn unplugged(&mut self, name: u32) {
        for cover in self.covers.extract_if(.., |c| c.output == Some(name)) {
            cover.remove();
        }
        for output in self.outputs.extract_if(.., |o| o.name == name) {
            if let Some(info) = output.info {
                info.destroy();
            }
            if output.output.version() >= 3 {
                output.output.release();
            }
        }
        self.tell_screens();
    }

    fn tell_screens(&self) {
        *self.screens.lock().unwrap() = self.outputs.iter().map(|o| o.size).collect();
    }

    fn pressed(&mut self, code: u32) {
        let Some(layout) = &self.layout else { return };
        let code = xkb::Keycode::new(code + 8);
        let mut sym = layout.key_get_one_sym(code);
        let mut text = layout.key_get_utf8(code);
        if let Some(compose) = self.compose.get_or_insert_with(|| compose(&self.context)) {
            compose.feed(sym);
            match compose.status() {
                xkb::Status::Composing => return,
                // The sign has a name of its own, which isn't that of its last key.
                xkb::Status::Composed => (text, sym) = (compose.utf8().unwrap_or_default(), compose.keysym().unwrap_or(sym)),
                xkb::Status::Cancelled => return compose.reset(),
                xkb::Status::Nothing => {}
            }
        }
        if sym.is_modifier_key() {
            return;
        }
        let on = |name| layout.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE);
        let modifiers = Modifiers {
            control: on(xkb::MOD_NAME_CTRL),
            alt: on(xkb::MOD_NAME_ALT),
            shift: on(xkb::MOD_NAME_SHIFT),
            platform: on(xkb::MOD_NAME_LOGO),
            function: false,
        };
        let key_char = Some(text).filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
        let key = Keystroke { modifiers, key: name(sym), key_char };
        crate::trace_key("the surface", &key);
        (self.found)(Found::Key(self.turn, key));
    }
}

/// The names GPUI gives to keys, as far as the launcher uses them.
fn name(sym: xkb::Keysym) -> String {
    let name = xkb::keysym_get_name(sym);
    let name = name.strip_prefix("KP_").unwrap_or(&name);
    match name {
        "Return" | "Enter" => "enter".into(),
        "Prior" => "pageup".into(),
        "Next" => "pagedown".into(),
        "ISO_Left_Tab" => "tab".into(),
        "BackSpace" | "Escape" | "Tab" | "Delete" | "Up" | "Down" | "Left" | "Right" | "Home" | "End" | "space" => name.to_lowercase(),
        _ => match xkb::keysym_to_utf8(sym).trim_matches('\0') {
            "" => name.to_lowercase(),
            text => text.to_lowercase(),
        },
    }
}

impl Cover {
    fn remove(self) {
        if let Some(v) = self.viewport {
            v.destroy();
        }
        self.layer.destroy();
        self.surface.destroy();
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, ()> for State {
    fn event(
        state: &mut State,
        layer: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        let Some(i) = state.covers.iter().position(|c| c.layer == *layer) else { return };
        match event {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                let cover = &mut state.covers[i];
                cover.there = true;
                layer.ack_configure(serial);
                if let Some(v) = &cover.viewport {
                    v.set_destination(width.max(1) as i32, height.max(1) as i32);
                }
                cover.surface.attach(Some(&state.buffer), 0, 0);
                cover.surface.damage(0, 0, i32::MAX, i32::MAX);
                cover.surface.commit();
            }
            zwlr_layer_surface_v1::Event::Closed => state.covers.remove(i).remove(),
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(state: &mut State, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        match event {
            wl_keyboard::Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } => {
                state.layout = keymap(&state.context, fd, size).map(|m| xkb::State::new(&m));
            }
            wl_keyboard::Event::Enter { .. } => {
                crate::trace("keyboard");
                state.got = true;
            }
            wl_keyboard::Event::Leave { .. } => {
                crate::trace("keyboard gone");
                state.hears.store(false, Relaxed);
            }
            wl_keyboard::Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                if let Some(layout) = &mut state.layout {
                    layout.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                }
            }
            wl_keyboard::Event::Key { key, state: WEnum::Value(wl_keyboard::KeyState::Pressed), .. } => state.pressed(key),
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(state: &mut State, seat: &WlSeat, event: wl_seat::Event, _: &(), _: &Connection, handle: &QueueHandle<State>) {
        let wl_seat::Event::Capabilities { capabilities } = event else { return };
        // Only what is there may be asked for, and it may come and go.
        let there = |what| capabilities.into_result().is_ok_and(|c| c.contains(what));
        let release = seat.version() >= 3;
        match there(wl_seat::Capability::Keyboard) {
            true if state.keyboard.is_none() => state.keyboard = Some(seat.get_keyboard(handle, ())),
            false => drop(state.keyboard.take().filter(|_| release).map(|k| k.release())),
            _ => {}
        }
        match there(wl_seat::Capability::Pointer) {
            true if state.pointer.is_none() => {
                let pointer = seat.get_pointer(handle, ());
                let shape = state.shapes.as_ref().map(|s| s.get_pointer(&pointer, handle, ()));
                state.pointer = Some((pointer, shape));
            }
            false => {
                if let Some((pointer, shape)) = state.pointer.take() {
                    if let Some(shape) = shape {
                        shape.destroy();
                    }
                    if release {
                        pointer.release();
                    }
                }
            }
            _ => {}
        }
        match there(wl_seat::Capability::Touch) {
            true if state.touch.is_none() => state.touch = Some(seat.get_touch(handle, ())),
            false => drop(state.touch.take().filter(|_| release).map(|t| t.release())),
            _ => {}
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(state: &mut State, _: &WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        match event {
            wl_pointer::Event::Enter { serial, .. } => {
                if let Some((_, Some(shape))) = &state.pointer {
                    shape.set_shape(serial, Shape::Default);
                }
            }
            wl_pointer::Event::Button { state: WEnum::Value(wl_pointer::ButtonState::Pressed), .. } => {
                (state.found)(Found::Outside(state.turn))
            }
            _ => {}
        }
    }
}

impl Dispatch<WlTouch, ()> for State {
    fn event(state: &mut State, _: &WlTouch, event: wl_touch::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        if let wl_touch::Event::Down { .. } = event {
            (state.found)(Found::Outside(state.turn));
        }
    }
}

impl Dispatch<ZxdgOutputV1, u32> for State {
    fn event(state: &mut State, _: &ZxdgOutputV1, event: zxdg_output_v1::Event, name: &u32, _: &Connection, _: &QueueHandle<State>) {
        if let zxdg_output_v1::Event::LogicalSize { width, height } = event
            && let Some(o) = state.outputs.iter_mut().find(|o| o.name == *name)
        {
            o.size = (width, height);
            state.tell_screens();
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        state: &mut State,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        match event {
            wl_registry::Event::Global { name, interface, version } if interface == WlOutput::interface().name => {
                state.plugged(registry, name, version)
            }
            wl_registry::Event::GlobalRemove { name } => state.unplugged(name),
            _ => {}
        }
    }
}

delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: ZwlrLayerShellV1);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_noop!(State: WpCursorShapeManagerV1);
delegate_noop!(State: WpCursorShapeDeviceV1);
delegate_noop!(State: ZxdgOutputManagerV1);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: ignore WlOutput);
