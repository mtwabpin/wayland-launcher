//! Two things GPUI doesn't offer, asked for on its own Wayland connection, with an event queue of our own:
//! an activation token, so that a program we start may take the focus, and the shape of the panel, which is smaller than its window:
//! blur behind it and clicks beside it that go to the window below.
use gpui_kit::{Bounds, Pixels, Window};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::sync::{Arc, Mutex};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop,
    backend::{Backend, ObjectId},
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_callback::{self, WlCallback}, wl_compositor::WlCompositor, wl_keyboard, wl_region::WlRegion, wl_registry, wl_seat, wl_surface::WlSurface},
};
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1, zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
};
use wayland_protocols::{
    ext::background_effect::v1::client::{
        ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1,
        ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
    },
    xdg::activation::v1::client::{
        xdg_activation_token_v1::{self, XdgActivationTokenV1},
        xdg_activation_v1::XdgActivationV1,
    },
};

pub struct Wayland {
    connection: Connection,
    queue: Mutex<(EventQueue<State>, State)>,
    handle: QueueHandle<State>,
    compositor: WlCompositor,
    seat: Option<wl_seat::WlSeat>,
    activation: Option<XdgActivationV1>,
    effects: Option<ExtBackgroundEffectManagerV1>,
    inhibit: Option<ZwpKeyboardShortcutsInhibitManagerV1>,
}

/// While it exists, the compositor's own shortcuts are off in our window.
pub struct ShortcutsOff(ZwpKeyboardShortcutsInhibitorV1, Connection);

impl Drop for ShortcutsOff {
    fn drop(&mut self) {
        self.0.destroy();
        let _ = self.1.flush();
    }
}

#[derive(Default)]
struct State {
    keyboard: Option<wl_keyboard::WlKeyboard>,
    /// The newest key press, or the moment the keyboard came to us: what the compositor wants to see before it gives focus away.
    serial: Option<u32>,
    token: Option<String>,
    shown: bool,
}

impl Wayland {
    /// None on anything but Wayland, or when the compositor lacks the basics.
    pub fn new(window: &Window) -> Option<Arc<Wayland>> {
        let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else { return None };
        // SAFETY: GPUI keeps this connection open until the process ends.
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
            inhibit: globals.bind(&handle, 1..=1, ()).ok(),
            seat,
            connection,
            queue: Mutex::new((queue, state)),
            handle,
        };
        Some(Arc::new(wayland))
    }

    /// Handles what has arrived. Without it, events would pile up while the user types.
    pub fn drain(&self) {
        if let Ok(mut queue) = self.queue.try_lock() {
            let (queue, state) = &mut *queue;
            let _ = queue.dispatch_pending(state);
        }
    }

    pub fn shortcuts_off(&self, surface: &WlSurface) -> Option<ShortcutsOff> {
        let inhibitor = self.inhibit.as_ref()?.inhibit_shortcuts(surface, self.seat.as_ref()?, &self.handle, ());
        Some(ShortcutsOff(inhibitor, self.connection.clone()))
    }

    /// From now until `shown`: whether the picture that is drawn next has been on the screen.
    pub fn tell_when_shown(&self, surface: &WlSurface) {
        self.queue.lock().unwrap().1.shown = false;
        surface.frame(&self.handle, ());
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
    }
}

/// Asking for a keyboard that isn't there ends the connection, and a keyboard may come and go.
impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(state: &mut State, seat: &wl_seat::WlSeat, event: wl_seat::Event, _: &(), _: &Connection, handle: &QueueHandle<State>) {
        let wl_seat::Event::Capabilities { capabilities } = event else { return };
        let there = capabilities.into_result().is_ok_and(|c| c.contains(wl_seat::Capability::Keyboard));
        if there && state.keyboard.is_none() {
            state.keyboard = Some(seat.get_keyboard(handle, ()));
        } else if !there && let Some(keyboard) = state.keyboard.take() && keyboard.version() >= 3 {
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
    fn event(state: &mut State, _: &XdgActivationTokenV1, event: xdg_activation_token_v1::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            state.token = Some(token);
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut State, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<State>) {}
}

delegate_noop!(State: ZwpKeyboardShortcutsInhibitManagerV1);
delegate_noop!(State: ignore ZwpKeyboardShortcutsInhibitorV1);
delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlRegion);
delegate_noop!(State: XdgActivationV1);
delegate_noop!(State: ExtBackgroundEffectSurfaceV1);
delegate_noop!(State: ignore ExtBackgroundEffectManagerV1);
