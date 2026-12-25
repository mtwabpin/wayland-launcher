//! A plain window to hide the wallpaper with, for tests/nested.sh: `testwin [--state fullscreen] [--pixels opaque]`. Ends by itself.
#[expect(dead_code)]
#[path = "../src/args.rs"]
mod args;

use std::io::Write;
use std::os::fd::AsFd;
use std::time::Duration;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_compositor::WlCompositor,
    wl_output::WlOutput,
    wl_region::WlRegion,
    wl_registry::WlRegistry,
    wl_shm::{Format, WlShm},
    wl_shm_pool::WlShmPool,
    wl_surface::WlSurface,
};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1, ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};

struct Win {
    qh: QueueHandle<Win>,
    compositor: WlCompositor,
    shm: WlShm,
    surface: WlSurface,
    size: (i32, i32),
    drawn: (i32, i32),
    pixels: Pixels,
    closed: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Pixels {
    /// No alpha channel, as from most games and video players.
    Opaque,
    /// An alpha channel, and a promise that it is all opaque. GTK and Qt do this.
    Promised,
    /// An alpha channel that happens to be full, without the promise.
    Full,
    /// See-through, like a terminal with some transparency.
    Glass,
}

fn main() -> Result<(), String> {
    let mut a = args::Args::new(std::env::args().skip(1));
    let seconds = a.number("--seconds", 0.1, 600.0)?.unwrap_or(5.0);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs_f64(seconds));
        unsafe { libc::_exit(0) }
    });
    let state = a.text("--state")?.unwrap_or("fullscreen".into());
    let pixels = match a.text("--pixels")?.as_deref() {
        None | Some("opaque") => Pixels::Opaque,
        Some("promised") => Pixels::Promised,
        Some("full") => Pixels::Full,
        Some("glass") => Pixels::Glass,
        Some(o) => return Err(format!("--pixels is opaque, promised, full or glass, not {o}")),
    };
    let blur = a.flag("--blur");
    let title = a.text("--title")?.unwrap_or("testwin".into());
    a.finish()?;

    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut queue) = registry_queue_init::<Win>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let err = |e: wayland_client::globals::BindError| e.to_string();
    let compositor: WlCompositor = globals.bind(&qh, 4..=6, ()).map_err(err)?;
    let base: XdgWmBase = globals.bind(&qh, 1..=6, ()).map_err(err)?;
    let shm: WlShm = globals.bind(&qh, 1..=1, ()).map_err(err)?;
    let surface = compositor.create_surface(&qh, ());
    let xdg = base.get_xdg_surface(&surface, &qh, ());
    let top = xdg.get_toplevel(&qh, ());
    top.set_app_id("testwin".into());
    top.set_title(title);
    match state.as_str() {
        "fullscreen" => top.set_fullscreen(None),
        "maximized" => top.set_maximized(),
        "window" => {}
        o => return Err(format!("--state is fullscreen, maximized or window, not {o}")),
    }
    if blur {
        let m: ExtBackgroundEffectManagerV1 = globals.bind(&qh, 1..=1, ()).map_err(err)?;
        let region = compositor.create_region(&qh, ());
        region.add(0, 0, i32::MAX, i32::MAX);
        m.get_background_effect(&surface, &qh, ()).set_blur_region(Some(&region));
    }
    surface.commit();
    let mut w = Win { qh, compositor, shm, surface, size: (0, 0), drawn: (0, 0), pixels, closed: false };
    while !w.closed {
        queue.blocking_dispatch(&mut w).map_err(|e| e.to_string())?;
    }
    Ok(())
}

impl Win {
    fn draw(&mut self) -> std::io::Result<()> {
        let (w, h) = if self.size.0 > 0 { self.size } else { (800, 500) };
        if self.drawn == (w, h) {
            return Ok(());
        }
        let bytes = (w * h * 4) as usize;
        let mut file = std::fs::File::from(rustix::fs::memfd_create("testwin", rustix::fs::MemfdFlags::CLOEXEC)?);
        // Blue, green, red, alpha, already multiplied by alpha.
        let pixel = if self.pixels == Pixels::Glass { [40u8, 20, 10, 128] } else { [140, 90, 60, 255] };
        file.write_all(&pixel.repeat(bytes / 4))?;
        let pool = self.shm.create_pool(file.as_fd(), bytes as i32, &self.qh, ());
        let format = if self.pixels == Pixels::Opaque { Format::Xrgb8888 } else { Format::Argb8888 };
        let buffer = pool.create_buffer(0, w, h, w * 4, format, &self.qh, ());
        pool.destroy();
        if self.pixels == Pixels::Promised {
            let all = self.compositor.create_region(&self.qh, ());
            all.add(0, 0, w, h);
            self.surface.set_opaque_region(Some(&all));
            all.destroy();
        }
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage_buffer(0, 0, w, h);
        self.drawn = (w, h);
        Ok(())
    }
}

impl Dispatch<XdgSurface, ()> for Win {
    fn event(win: &mut Win, xdg: &XdgSurface, event: xdg_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Win>) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg.ack_configure(serial);
            if let Err(e) = win.draw() {
                eprintln!("testwin: {e}");
                win.closed = true;
            }
            win.surface.commit();
        }
    }
}
impl Dispatch<XdgToplevel, ()> for Win {
    fn event(win: &mut Win, _: &XdgToplevel, event: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Win>) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => win.size = (width, height),
            xdg_toplevel::Event::Close => win.closed = true,
            _ => {}
        }
    }
}
impl Dispatch<XdgWmBase, ()> for Win {
    fn event(_: &mut Win, base: &XdgWmBase, event: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Win>) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            base.pong(serial);
        }
    }
}
delegate_noop!(Win: ignore WlRegistry);
impl Dispatch<WlRegistry, GlobalListContents> for Win {
    fn event(
        _: &mut Win,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Win>,
    ) {
    }
}
delegate_noop!(Win: ignore WlSurface);
delegate_noop!(Win: ignore WlShm);
delegate_noop!(Win: ignore WlBuffer);
delegate_noop!(Win: ignore WlOutput);
delegate_noop!(Win: ignore ExtBackgroundEffectManagerV1);
delegate_noop!(Win: ExtBackgroundEffectSurfaceV1);
delegate_noop!(Win: WlCompositor);
delegate_noop!(Win: WlRegion);
delegate_noop!(Win: WlShmPool);
