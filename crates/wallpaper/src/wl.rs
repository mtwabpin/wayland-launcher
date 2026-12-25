//! What the compositor says.
use crate::app::App;
use crate::pace::Ns;
use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::{
    wl_callback, wl_callback::WlCallback, wl_compositor::WlCompositor, wl_output, wl_output::WlOutput, wl_pointer, wl_pointer::WlPointer,
    wl_region::WlRegion, wl_registry, wl_registry::WlRegistry, wl_seat, wl_seat::WlSeat, wl_surface::WlSurface,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1, ext_idle_notification_v1::ExtIdleNotificationV1, ext_idle_notifier_v1::ExtIdleNotifierV1,
};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, wp_fractional_scale_v1, wp_fractional_scale_v1::WpFractionalScaleV1,
};
use wayland_protocols::wp::presentation_time::client::{
    wp_presentation, wp_presentation::WpPresentation, wp_presentation_feedback, wp_presentation_feedback::WpPresentationFeedback,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::ZwlrLayerShellV1, zwlr_layer_surface_v1, zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
};

impl Dispatch<WlRegistry, GlobalListContents> for App {
    fn event(
        app: &mut App,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        match event {
            wl_registry::Event::Global { name, interface, version } if interface == WlOutput::interface().name => {
                app.add_screen(registry, name, version)
            }
            wl_registry::Event::GlobalRemove { name } => app.remove_screen(name),
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, u32> for App {
    fn event(app: &mut App, _: &WlOutput, event: wl_output::Event, global: &u32, _: &Connection, _: &QueueHandle<App>) {
        let Some(s) = app.screens.iter_mut().find(|s| s.global == *global) else { return };
        match event {
            wl_output::Event::Name { name } => s.name = name,
            wl_output::Event::Mode { flags: WEnum::Value(f), width, height, refresh } if f.contains(wl_output::Mode::Current) => {
                s.mode = (width, height, refresh);
                if let Some(v) = &mut s.view {
                    v.pace.refresh = 0;
                }
            }
            wl_output::Event::Geometry { transform: WEnum::Value(t), .. } => {
                use wl_output::Transform::{_90, _270, Flipped90, Flipped270};
                s.turned = matches!(t, _90 | _270 | Flipped90 | Flipped270);
            }
            wl_output::Event::Done if !s.known => {
                s.known = true;
                app.refresh();
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, u32> for App {
    fn event(
        app: &mut App,
        layer: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        global: &u32,
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                layer.ack_configure(serial);
                if let Some(v) = app.view(*global) {
                    let size = (width.max(1), height.max(1));
                    v.dirty |= v.logical != size || !v.configured;
                    v.logical = size;
                    v.configured = true;
                }
            }
            zwlr_layer_surface_v1::Event::Closed => {
                if let Some(i) = app.screens.iter().position(|s| s.global == *global) {
                    app.close_view(i);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WpFractionalScaleV1, u32> for App {
    fn event(
        app: &mut App,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        global: &u32,
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && let Some(v) = app.view(*global)
        {
            // The first frame already has this size if the guess from the monitor's mode was right.
            let side = |n: u32| (n as f64 * scale as f64 / 120.0).round() as u32;
            let fits = v.scale.is_none() && v.buffer == (side(v.logical.0), side(v.logical.1));
            v.dirty |= v.scale != Some(scale) && !fits;
            v.scale = Some(scale);
        }
    }
}

impl Dispatch<WlCallback, (u32, u64)> for App {
    fn event(app: &mut App, _: &WlCallback, _: wl_callback::Event, (global, seq): &(u32, u64), _: &Connection, _: &QueueHandle<App>) {
        if let Some(v) = app.view(*global)
            && v.waiting.is_some_and(|w| w.0 == *seq)
        {
            v.waiting = None;
        }
    }
}

impl Dispatch<WpPresentation, ()> for App {
    fn event(app: &mut App, _: &WpPresentation, event: wp_presentation::Event, _: &(), _: &Connection, _: &QueueHandle<App>) {
        if let wp_presentation::Event::ClockId { clk_id } = event {
            app.presentation_clock = clk_id;
        }
    }
}

impl Dispatch<WpPresentationFeedback, u32> for App {
    fn event(
        app: &mut App,
        _: &WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        global: &u32,
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        let monotonic = app.presentation_clock == 1;
        let Some(v) = app.view(*global) else { return };
        match event {
            wp_presentation_feedback::Event::Presented { tv_sec_hi, tv_sec_lo, tv_nsec, refresh, flags, .. } => {
                let t = ((tv_sec_hi as i64) << 32 | tv_sec_lo as i64) * 1_000_000_000 + tv_nsec as i64;
                let vsync =
                    monotonic && refresh > 0 && matches!(flags, WEnum::Value(f) if f.contains(wp_presentation_feedback::Kind::Vsync));
                if refresh > 0 {
                    v.pace.refresh = refresh as Ns;
                }
                v.pace.vblank = vsync.then_some(t);
                if v.stats.presents.len() < 100_000 {
                    v.stats.presents.push(t);
                }
            }
            wp_presentation_feedback::Event::Discarded => v.stats.discarded += 1,
            _ => {}
        }
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for App {
    fn event(
        app: &mut App,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        match event {
            ext_idle_notification_v1::Event::Idled => app.idle = true,
            ext_idle_notification_v1::Event::Resumed => app.idle = false,
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for App {
    fn event(app: &mut App, seat: &WlSeat, event: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<App>) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(can) } = event else { return };
        if !can.contains(wl_seat::Capability::Pointer) {
            app.pointer_gone();
            if let Some((pointer, shape)) = app.pointer.take() {
                shape.destroy();
                if pointer.version() >= 3 {
                    pointer.release();
                }
            }
        } else if let Some(cursors) = app.cursors.as_ref().filter(|_| app.pointer.is_none()) {
            let pointer = seat.get_pointer(qh, ());
            let shape = cursors.get_pointer(&pointer, qh, ());
            app.pointer = Some((pointer, shape));
        }
    }
}

const LEFT: u32 = 0x110;

impl Dispatch<WlPointer, ()> for App {
    fn event(app: &mut App, _: &WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<App>) {
        let at = match event {
            wl_pointer::Event::Enter { serial, surface, surface_x, surface_y } => {
                if let Some((_, shape)) = &app.pointer {
                    shape.set_shape(serial, Shape::Default);
                }
                app.under_pointer = app.screens.iter().find(|s| s.view.as_ref().is_some_and(|v| v.surface == surface)).map(|s| s.global);
                (surface_x, surface_y)
            }
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => (surface_x, surface_y),
            wl_pointer::Event::Leave { .. } => return app.pointer_gone(),
            wl_pointer::Event::Button { button: LEFT, state: WEnum::Value(state), .. } => {
                if let Some(v) = app.under_pointer.and_then(|g| app.view(g)) {
                    v.pointer_pressed(state == wl_pointer::ButtonState::Pressed);
                }
                return;
            }
            _ => return,
        };
        if let Some(v) = app.under_pointer.and_then(|g| app.view(g)) {
            v.pointer_at(at.0, at.1);
        }
    }
}

impl App {
    fn pointer_gone(&mut self) {
        if let Some(v) = self.under_pointer.take().and_then(|g| self.view(g)) {
            v.pointer_pressed(false);
        }
    }
}

delegate_noop!(App: ignore WlSurface);
delegate_noop!(App: WpCursorShapeManagerV1);
delegate_noop!(App: WpCursorShapeDeviceV1);
delegate_noop!(App: WlCompositor);
delegate_noop!(App: WlRegion);
delegate_noop!(App: ZwlrLayerShellV1);
delegate_noop!(App: WpViewporter);
delegate_noop!(App: WpViewport);
delegate_noop!(App: WpFractionalScaleManagerV1);
delegate_noop!(App: ExtIdleNotifierV1);
