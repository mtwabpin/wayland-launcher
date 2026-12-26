//! Two things GPUI doesn't offer, asked for on its own Wayland connection, with an event queue of our own:
//! an activation token, so that a program we start may take the focus, and the shape of the panel, which is smaller than its window:
//! blur behind it and clicks beside it that go to the window below.
use gpui_kit::{Bounds, Pixels, Window};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::sync::{Arc, Mutex};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
    backend::{Backend, ObjectId},
    delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_callback::{self, WlCallback},
        wl_compositor::WlCompositor,
        wl_keyboard,
        wl_region::WlRegion,
        wl_registry, wl_seat,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::{
    ext::background_effect::v1::client::{
        ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1, ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
    },
    xdg::activation::v1::client::{
        xdg_activation_token_v1::{self, XdgActivationTokenV1},
        xdg_activation_v1::XdgActivationV1,
    },
};
use xkbcommon::xkb;

pub struct Wayland {
    connection: Connection,
    queue: Mutex<(EventQueue<State>, State)>,
    handle: QueueHandle<State>,
    compositor: WlCompositor,
    seat: Option<wl_seat::WlSeat>,
    activation: Option<XdgActivationV1>,
    effects: Option<ExtBackgroundEffectManagerV1>,
}

#[derive(Default)]
struct State {
    keyboard: Option<wl_keyboard::WlKeyboard>,
    /// The newest key press, or the moment the keyboard came to us: what the compositor wants to see before it gives focus away.
    serial: Option<u32>,
    token: Option<String>,
    shown: bool,
    /// For each of `Once`.
    presses: [Presses; 2],
}

/// Keys that do something once, however long they are held.
#[derive(Clone, Copy)]
pub enum Once {
    Enter,
    Space,
}
const ONCE: [&[u32]; 2] = [&[xkb::keysyms::KEY_Return, xkb::keysyms::KEY_KP_Enter], &[xkb::keysyms::KEY_space, xkb::keysyms::KEY_KP_Space]];

#[derive(Default)]
struct Presses {
    /// The keys that are this one, as the compositor numbers them. None when it didn't tell.
    keys: Option<Vec<u32>>,
    /// How often one of them was pressed, less those that were asked for.
    count: u32,
}

impl Wayland {
    /// None on anything but Wayland, or when the compositor lacks the basics.
    pub fn new(window: &Window) -> Option<Arc<Wayland>> {
        let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else { return None };
        // SAFETY: GPUI keeps this connection open until the process ends, because main.rs ends it before GPUI cleans up.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let connection = Connection::from_backend(backend);
        let (globals, mut queue) = registry_queue_init::<State>(&connection).ok()?;
        let handle = queue.handle();
        let seat: Option<wl_seat::WlSeat> = globals.bind(&handle, 1..=5, ()).ok();
        let mut state = State::default();
        queue.roundtrip(&mut state).ok()?; // The seat tells what it has.
        let wayland = Wayland {
            compositor: globals.bind(&handle, 1..=5, ()).ok()?,
            activation: globals.bind(&handle, 1..=1, ()).ok(),
            effects: globals.bind(&handle, 1..=1, ()).ok(),
            seat,
            connection,
            queue: Mutex::new((queue, state)),
            handle,
        };
        Some(Arc::new(wayland))
    }

    /// What the compositor has closed the connection for, if it said so.
    pub fn complaint(&self) -> Option<String> {
        let _ = self.connection.flush(); // Finds out.
        self.connection.protocol_error().map(|e| format!("error {} of {}", e.code, e.object_interface))
    }

    /// For tests: as if the compositor were gone.
    #[cfg(debug_assertions)]
    pub fn lose(&self) {
        use std::os::fd::AsRawFd;
        // SAFETY: the file is open as long as the connection is there.
        unsafe { libc::shutdown(self.connection.backend().poll_fd().as_raw_fd(), libc::SHUT_RDWR) };
    }

    /// Handles what has arrived. Without it, events would pile up while the user types.
    pub fn drain(&self) {
        if let Ok(mut queue) = self.queue.try_lock() {
            let (queue, state) = &mut *queue;
            let _ = queue.dispatch_pending(state);
        }
    }

    /// From now until `shown`: whether the picture that is drawn next has been on the screen.
    pub fn tell_when_shown(&self, surface: &WlSurface) {
        self.queue.lock().unwrap().1.shown = false;
        surface.frame(&self.handle, ());
    }

    /// Whether an Enter or a space that GPUI reports comes from a finger. While the key is held down, GPUI makes up more of them. Ask for each one.
    pub fn pressed(&self, key: Once) -> bool {
        self.drain();
        let presses = &mut self.queue.lock().unwrap().1.presses[key as usize];
        let real = presses.count > 0 || presses.keys.is_none();
        presses.count = presses.count.saturating_sub(1);
        real
    }

    /// A new window: what was pressed before is of no interest.
    pub fn forget_presses(&self) {
        self.drain();
        self.queue.lock().unwrap().1.presses.iter_mut().for_each(|p| p.count = 0);
    }

    pub fn shown(&self) -> bool {
        self.drain();
        self.queue.lock().unwrap().1.shown
    }

    /// Asks for a token and waits for the answer, usually far less than a millisecond. Not for the window's thread.
    pub fn token(&self, surface: &WlSurface) -> Option<String> {
        let mut queue = self.queue.lock().unwrap();
        let (queue, state) = &mut *queue;
        queue.dispatch_pending(state).ok()?;
        let token = self.activation.as_ref()?.get_activation_token(&self.handle, ());
        if let (Some(serial), Some(seat)) = (state.serial, &self.seat) {
            token.set_serial(serial, seat);
        }
        token.set_surface(surface);
        token.commit();
        state.token = None;
        queue.roundtrip(state).ok()?;
        token.destroy();
        state.token.take()
    }
}

/// The part of a window that is the panel.
pub struct Shape {
    wayland: Arc<Wayland>,
    pub surface: WlSurface,
    effect: Option<ExtBackgroundEffectSurfaceV1>,
    now: Option<[i32; 5]>,
}

impl Shape {
    /// The window must not ask GPUI for blur: a surface can have only one owner of its effects.
    pub fn new(wayland: &Arc<Wayland>, window: &Window) -> Option<Shape> {
        let RawWindowHandle::Wayland(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw() else { return None };
        // SAFETY: the surface is alive while its window is.
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), handle.surface.as_ptr().cast()) }.ok()?;
        let surface = WlSurface::from_id(&wayland.connection, id).ok()?;
        let effect = wayland.effects.as_ref().map(|e| e.get_background_effect(&surface, &wayland.handle, ()));
        Some(Shape { wayland: wayland.clone(), surface, effect, now: None })
    }

    /// Takes effect together with the frame that is being drawn.
    pub fn set(&mut self, panel: Bounds<Pixels>, radius: f32) {
        let edge = |v: Pixels| f32::from(v).round() as i32;
        let (x, y) = (edge(panel.left()), edge(panel.top()));
        let new = [x, y, edge(panel.right()) - x, edge(panel.bottom()) - y, radius as i32];
        if self.now.replace(new) == Some(new) {
            return;
        }
        let [x, y, w, h, r] = new;
        let region = self.wayland.compositor.create_region(&self.wayland.handle, ());
        region.add(x, y + r, w, h - 2 * r);
        for row in 0..r {
            let up = r as f32 - row as f32 - 0.5;
            let inset = (r as f32 - ((r * r) as f32 - up * up).sqrt()).ceil() as i32;
            region.add(x + inset, y + row, w - 2 * inset, 1);
            region.add(x + inset, y + h - 1 - row, w - 2 * inset, 1);
        }
        self.surface.set_input_region(Some(&region));
        if let Some(effect) = &self.effect {
            effect.set_blur_region(Some(&region));
        }
        region.destroy();
    }
}

impl Drop for Shape {
    fn drop(&mut self) {
        if let Some(effect) = &self.effect {
            effect.destroy();
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(state: &mut State, _: &wl_keyboard::WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        if let wl_keyboard::Event::Enter { serial, .. } | wl_keyboard::Event::Key { serial, .. } = event {
            state.serial = Some(serial);
        }
        match event {
            wl_keyboard::Event::Key { key, state: WEnum::Value(wl_keyboard::KeyState::Pressed), .. } => {
                for p in &mut state.presses {
                    p.count += p.keys.as_ref().is_some_and(|keys| keys.contains(&key)) as u32;
                }
            }
            // Not the usual numbers: a key may be made an Enter, and a program that types makes up its own.
            wl_keyboard::Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } => {
                let context = xkb::Context::new(xkb::CONTEXT_NO_DEFAULT_INCLUDES);
                let map = crate::keys::keymap(&context, fd, size);
                for (p, signs) in state.presses.iter_mut().zip(ONCE) {
                    p.keys = map.as_ref().map(|map| {
                        let mut keys = vec![];
                        map.key_for_each(|map, key| {
                            let is_it = |layout| map.key_get_syms_by_level(key, layout, 0).iter().any(|s| signs.contains(&s.raw()));
                            if (0..map.num_layouts_for_key(key)).any(is_it) {
                                keys.push(key.raw().saturating_sub(8));
                            }
                        });
                        keys
                    });
                }
            }
            _ => {}
        }
    }
}

/// Asking for a keyboard that isn't there ends the connection, and a keyboard may come and go.
impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(state: &mut State, seat: &wl_seat::WlSeat, event: wl_seat::Event, _: &(), _: &Connection, handle: &QueueHandle<State>) {
        let wl_seat::Event::Capabilities { capabilities } = event else { return };
        let there = capabilities.into_result().is_ok_and(|c| c.contains(wl_seat::Capability::Keyboard));
        if there && state.keyboard.is_none() {
            state.keyboard = Some(seat.get_keyboard(handle, ()));
        } else if !there
            && let Some(keyboard) = state.keyboard.take()
            && keyboard.version() >= 3
        {
            keyboard.release();
        }
    }
}

impl Dispatch<WlCallback, ()> for State {
    fn event(state: &mut State, _: &WlCallback, _: wl_callback::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        state.shown = true;
    }
}

impl Dispatch<XdgActivationTokenV1, ()> for State {
    fn event(
        state: &mut State,
        _: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            state.token = Some(token);
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut State,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
    }
}

delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlRegion);
delegate_noop!(State: XdgActivationV1);
delegate_noop!(State: ExtBackgroundEffectSurfaceV1);
delegate_noop!(State: ignore ExtBackgroundEffectManagerV1);
