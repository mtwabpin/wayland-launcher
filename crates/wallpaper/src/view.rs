//! The wallpaper on one monitor: when it draws and how.
//!
//! A light shader draws straight into the window. A heavy one draws into a picture of its own, a few milliseconds of work at a time, and
//! only the finished picture goes to the compositor: it would otherwise have to wait for ours before it can draw its own next frame.
use crate::compiler::{Compiled, Key};
use crate::governor::Governor;
use crate::numbers::{Change, Numbers};
use crate::pace::{MS, Ns, Pace, now};
use khronos_egl::Surface as EglSurface;
use launcher_shader::egl::Egl;
use launcher_shader::{Canvas, Frame, Header, Look, Part, Pointer, Renderer, START, date};
use std::collections::{BTreeMap, VecDeque};
use std::os::fd::OwnedFd;
use std::rc::Rc;
use wayland_client::Proxy;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::ZwlrLayerSurfaceV1;

/// From one wallpaper to the next.
const FADE: Ns = 800 * MS;
const FADE_FPS: f64 = 60.0;
/// Single jobs for the graphics card, so that other programs get a turn in between. Milliseconds.
const STRIP: f64 = 1.0;
/// What is handed over in one go. A frame that takes longer than half of it is drawn the careful way.
pub const BATCH: f64 = 8.0;
/// The clock starts again after two hours, before 32-bit numbers get too coarse for smooth movement.
const LONGEST: f64 = 7200.0;
/// A still picture of a scene that follows the hour is drawn again this often.
const STALE: Ns = 60_000 * MS;
/// So long after the pointer has moved, a picture that asks for its age may still change.
const SETTLE: Ns = 6_000 * MS;
/// The compositor hasn't asked for another picture for so long: nobody sees this one.
const UNSEEN: Ns = 200 * MS;
/// A number so soon after another one belongs to a row of them. That moves by itself and doesn't fade.
const ROW: Ns = 1_000 * MS;

/// What is on it.
#[derive(Clone)]
pub struct Scene {
    pub key: Key,
    pub compiled: Rc<Compiled>,
    pub numbers: Numbers,
}

impl Scene {
    pub fn header(&self) -> &Header {
        &self.compiled.shader.header
    }
}

/// One that plays once over the wallpaper, and how far it is.
pub struct Play {
    pub scene: Scene,
    clock: f64,
}

pub struct View {
    pub surface: WlSurface,
    pub layer: ZwlrLayerSurfaceV1,
    pub viewport: WpViewport,
    pub fraction: Option<WpFractionalScaleV1>,
    window: Option<(wayland_egl::WlEglSurface, EglSurface)>,
    pub logical: (u32, u32),
    /// The compositor's scale times 120, once it says so.
    pub scale: Option<u32>,
    pub buffer: (u32, u32),
    pub configured: bool,
    /// Draw once, even when paused or hidden: first frame, new size, new shader.
    pub dirty: bool,
    /// Number of the frame the compositor hasn't called back for yet, and since when.
    pub waiting: Option<(u64, Ns)>,
    pub scene: Option<Scene>,
    pub pace: Pace,
    /// Animation time in seconds. Stands still while nothing is drawn.
    pub clock: f64,
    seq: u64,
    /// So long pictures of this scene were drawn, without the time in which it stood still, and when the last one was.
    pub drawn: Ns,
    last: Option<Ns>,
    /// The scene drawn the careful way, and whether it is complete and up to date.
    canvas: Option<Canvas>,
    canvas_full: bool,
    work: Option<Work>,
    /// The old picture that fades away, and since when: from the first frame that has the new one.
    ghost: Option<(Canvas, Option<Ns>)>,
    pub play: Option<Play>,
    /// Milliseconds of the graphics card for the last picture, or a guess.
    pub cost: f64,
    cost_so_far: f64,
    pub governor: Governor,
    pub stats: Stats,
    /// It takes pointer input, because the shader has a use for it.
    pub touchable: bool,
    hand: Hand,
    /// A number that the scene follows has changed, and that isn't drawn yet.
    news: bool,
    /// When one of them changed last.
    heard: Option<Ns>,
}

/// The pointer over this monitor, in points from its top left.
#[derive(Default)]
struct Hand {
    at: Option<(f64, f64)>,
    moved: Ns,
    pressed: bool,
    pulled: (f64, f64),
    clicked: (f64, f64),
    just_clicked: bool,
    /// Something of this isn't drawn yet.
    news: bool,
}

/// What a picture shows, apart from its scene. The same for all parts of it.
#[derive(Clone, Copy)]
struct Moment {
    time: f64,
    date: [f32; 4],
    pointer: Pointer,
}

/// A picture that is only partly drawn.
struct Work {
    next_row: u32,
    /// Readable when the last batch is finished. None where the driver has no such thing: then it is finished already.
    fence: Option<OwnedFd>,
    moment: Moment,
    /// With its numbers as they were when it began. Otherwise its parts wouldn't fit together.
    scene: Scene,
    values: BTreeMap<String, f32>,
}

#[derive(Default)]
pub struct Stats {
    pub since: Ns,
    pub draws: u64,
    pub presents: Vec<Ns>,
    pub gpu_ms: Vec<f64>,
    pub discarded: u64,
}

/// What drawing needs from the rest of the process.
pub struct Tools<'a> {
    pub egl: &'a Egl,
    pub renderer: &'a mut Renderer,
    /// Which monitor each running GPU timer belongs to, and whether it is the last one of a picture.
    pub timing: &'a mut VecDeque<(u32, bool)>,
    pub look: &'a Look,
    pub values: &'a BTreeMap<String, f32>,
}

/// How it may move just now.
#[derive(Clone, Copy)]
pub struct Rules {
    pub moves: bool,
    /// Draw a still scene that follows the hour once a minute.
    pub refresh: bool,
    /// The user wants no movement, now and later. Of a shader that plays once there is only the end.
    pub never: bool,
    pub max_fps: f64,
}

/// What a monitor needs next.
pub enum Next {
    Nothing,
    At(Ns),
    /// A batch is at work: wait for its fence.
    Batch,
}

impl View {
    pub fn new(surface: WlSurface, layer: ZwlrLayerSurfaceV1, viewport: WpViewport, fraction: Option<WpFractionalScaleV1>) -> View {
        View {
            surface,
            layer,
            viewport,
            fraction,
            window: None,
            logical: (0, 0),
            scale: None,
            buffer: (0, 0),
            configured: false,
            dirty: true,
            waiting: None,
            scene: None,
            pace: Pace::default(),
            clock: START,
            seq: 0,
            drawn: 0,
            last: None,
            canvas: None,
            canvas_full: false,
            work: None,
            ghost: None,
            play: None,
            cost: 0.0,
            cost_so_far: 0.0,
            governor: Governor::default(),
            stats: Stats { since: now(), ..Stats::default() },
            touchable: false,
            hand: Hand::default(),
            news: false,
            heard: None,
        }
    }

    pub fn fence(&self) -> Option<&OwnedFd> {
        self.work.as_ref()?.fence.as_ref()
    }

    pub fn pointer_at(&mut self, x: f64, y: f64) {
        self.hand.at = Some((x, y));
        if self.hand.pressed {
            self.hand.pulled = (x, y);
        }
        (self.hand.moved, self.hand.news) = (now(), true);
    }

    pub fn pointer_pressed(&mut self, down: bool) {
        let Some(at) = self.hand.at.filter(|_| self.hand.pressed != down) else { return };
        if down {
            (self.hand.pulled, self.hand.clicked, self.hand.just_clicked) = (at, at, true);
        }
        (self.hand.pressed, self.hand.moved, self.hand.news) = (down, now(), true);
    }

    fn moment(&self) -> Moment {
        let (h, height) = (&self.hand, self.buffer.1 as f32);
        let scale = [self.buffer.0 as f64 / self.logical.0 as f64, self.buffer.1 as f64 / self.logical.1 as f64];
        let pixels = |(x, y): (f64, f64)| [(x * scale[0]) as f32, height - (y * scale[1]) as f32];
        let age = (now() - h.moved) as f32 / 1e9;
        let pointer = match h.at {
            Some(at) => {
                let (pulled, clicked) = if h.clicked == (0.0, 0.0) { ([0.0; 2], [0.0; 2]) } else { (pixels(h.pulled), pixels(h.clicked)) };
                Pointer { at: Some(pixels(at)), age, pressed: h.pressed, pulled, clicked, just_clicked: h.just_clicked }
            }
            None => Pointer::default(),
        };
        Moment { time: self.clock, date: date(None), pointer }
    }

    /// The rate asked for, before the governor has its say.
    pub fn asked(&self, max_fps: f64) -> f64 {
        let of = |s: &Scene| s.header().fps.unwrap_or(30.0);
        let playing = self.play.as_ref().map_or(0.0, |p| of(&p.scene));
        self.scene.as_ref().map_or(30.0, of).max(playing).min(max_fps)
    }

    /// It plays once and isn't at its end: when that is.
    fn end(&self) -> Option<f64> {
        self.scene.as_ref()?.header().once.filter(|end| self.clock < *end)
    }

    /// Whether there is another picture of the scene after this one.
    fn animated(&self, rules: Rules) -> bool {
        let moves = |s: &Scene| s.compiled.shader.animated && (s.header().once.is_none() || self.end().is_some());
        rules.moves && !self.governor.stopped() && self.scene.as_ref().is_some_and(moves)
    }

    pub fn next(&mut self, rules: Rules, refresh: Ns) -> Next {
        // What plays over the wallpaper is over then. It would stand there, or begin on another day.
        self.dirty |= rules.never && self.play.take().is_some();
        let Some(scene) = self.scene.as_ref().filter(|_| self.configured) else { return Next::Nothing };
        if self.work.is_some() {
            return Next::Batch;
        }
        let animated = self.animated(rules);
        let playing = self.play.is_some() && rules.moves;
        // It will never get there by itself.
        self.dirty |= (rules.never || self.governor.stopped()) && self.end().is_some();
        let stale = scene.compiled.shader.uses_date && rules.refresh;
        // A shader that moves anyway shows the pointer with its next frame. A still one needs a frame for it, though never more a second.
        let settling = scene.compiled.shader.uses_pointer_age && self.hand.at.is_some() && now() - self.hand.moved < SETTLE;
        let touched = self.touchable && rules.moves && !self.governor.stopped() && (self.hand.news || settling);
        // The same for the numbers it follows, however many come. While nobody sees it they wait, and what they are then counts.
        let told = self.news && rules.refresh && !self.governor.stopped();
        let fps = if self.ghost.is_some() { FADE_FPS.min(rules.max_fps) } else { self.governor.fps(self.asked(rules.max_fps)) };
        self.pace.cap = (1e9 / fps) as Ns;
        if self.pace.refresh == 0 {
            self.pace.refresh = refresh;
        }
        match self.waiting {
            // It may be hidden. A slider that moves quickly doesn't need more pictures than the monitor shows.
            Some((_, since)) if self.dirty => Next::At(since + UNSEEN),
            None if self.dirty => Next::At(0),
            None if self.ghost.is_some() || animated || touched || playing || told => Next::At(self.pace.next()),
            None if stale => Next::At(self.pace.last().unwrap_or(0) + STALE),
            _ => Next::Nothing,
        }
    }

    /// Starts the next frame, and finishes it if it is a light one.
    pub fn start(&mut self, t: &mut Tools, global: u32, rules: Rules, pixels_wide: i32) -> Result<bool, String> {
        if self.scene.is_none() {
            return Ok(false);
        }
        self.open_window(t, pixels_wide)?;
        let fading = self.ghost.as_ref().is_some_and(|g| g.1.is_none_or(|since| now() - since < FADE));
        if self.ghost.is_some() && !fading {
            self.drop_ghost(t);
        }
        let careful = self.careful();
        let animated = self.animated(rules);
        let step = self.pace.drawn(now()) as f64 / 1e9;
        self.play_on(if rules.moves { step } else { 0.0 });
        if (fading || self.play.is_some()) && careful && self.canvas_full {
            // The new picture stands still until the old one is gone: drawing it again would make the change stutter. The same goes for one
            // that something plays over.
            self.dirty = false;
            self.present(t);
            return Ok(true);
        }
        if animated {
            self.clock += step;
            if self.clock > LONGEST {
                self.remember(t);
                self.clock = START;
            }
        }
        if let Some(end) = self.end().filter(|_| rules.never || self.governor.stopped()) {
            self.remember(t);
            self.clock = end;
        }
        if let Some(s) = &mut self.scene {
            self.clock = self.clock.min(s.compiled.shader.header.once.unwrap_or(f64::MAX));
            let last = s.compiled.shader.header.once.is_some_and(|end| self.clock >= end);
            if animated && !last {
                s.numbers.go_on(&s.compiled.shader.header, step as f32);
            } else {
                s.numbers.arrive();
            }
        }
        let Some(scene) = self.scene.clone() else { return Ok(false) };
        self.dirty = false;
        let moment = self.moment();
        (self.hand.news, self.hand.just_clicked, self.news) = (false, false, false);
        if careful {
            if self.canvas.as_ref().is_none_or(|c| (c.width, c.height) != self.buffer) {
                self.canvas.take().into_iter().for_each(|c| c.delete(t.renderer));
                self.canvas = Some(Canvas::new(t.renderer, self.buffer.0, self.buffer.1)?);
            }
            self.canvas_full = false;
            self.work = Some(Work { next_row: 0, fence: None, moment, scene, values: t.values.clone() });
            self.batch(t, global);
            return Ok(false);
        }
        self.canvas.take().into_iter().for_each(|c| c.delete(t.renderer));
        self.canvas_full = false;
        unbind(t.renderer);
        let timed =
            t.renderer.timed(|r| draw(r, t.look, t.values, &scene, self.buffer, self.density(), moment, 0..self.buffer.1, self.cost));
        if timed {
            t.timing.push_back((global, true));
        }
        self.present(t);
        Ok(true)
    }

    /// The batch at work is finished: draw the next one, or show the picture. True when it is on its way to the screen.
    pub fn go_on(&mut self, t: &mut Tools, global: u32) -> Result<bool, String> {
        let Some(work) = &self.work else { return Ok(false) };
        if work.next_row < self.buffer.1 {
            self.make_current(t)?;
            self.batch(t, global);
            return Ok(false);
        }
        self.work = None;
        self.canvas_full = true;
        self.make_current(t)?;
        self.present(t);
        Ok(true)
    }

    fn careful(&self) -> bool {
        // Stays with one way when the cost is close to the border.
        self.cost > if self.canvas.is_some() { BATCH / 4.0 } else { BATCH / 2.0 }
    }

    /// Pixels for one point of the desktop.
    fn density(&self) -> f32 {
        self.buffer.0 as f32 / self.logical.0 as f32
    }

    fn batch(&mut self, t: &mut Tools, global: u32) {
        let (Some(work), Some(canvas)) = (&mut self.work, &self.canvas) else { return };
        let height = self.buffer.1;
        let rows = ((height as f64 * BATCH / self.cost.max(0.1)) as u32).clamp(1, height);
        let (from, to) = (work.next_row, (work.next_row + rows).min(height));
        work.next_row = to;
        canvas.bind(t.renderer);
        let density = self.buffer.0 as f32 / self.logical.0 as f32;
        let started = now();
        let timed =
            t.renderer.timed(|r| draw(r, t.look, &work.values, &work.scene, self.buffer, density, work.moment, from..to, self.cost));
        work.fence = t.egl.fence(&t.renderer.gl);
        if work.fence.is_none() {
            t.renderer.finish(std::time::Duration::from_secs(4));
        }
        if timed {
            t.timing.push_back((global, to == height));
        } else {
            // No timer in this driver. Without a fence the processor's clock does.
            self.cost_so_far += (now() - started) as f64 / 1e6;
        }
    }

    /// A timer of this monitor has run out. The cost of a whole picture, once it is known.
    pub fn timed(&mut self, ms: f64, last: bool) -> Option<f64> {
        self.cost_so_far += ms;
        if !last {
            return None;
        }
        self.cost = std::mem::take(&mut self.cost_so_far);
        if self.stats.gpu_ms.len() < 100_000 {
            self.stats.gpu_ms.push(self.cost);
        }
        Some(self.cost)
    }

    /// Keeps the picture as it is now, to fade from it to whatever changes next.
    pub fn remember(&mut self, t: &mut Tools) {
        let Some(scene) = self.scene.clone() else { return };
        if self.seq == 0 || self.window.is_none() || self.make_current(t).is_err() {
            return;
        }
        let finished = if self.canvas_full { self.canvas.take() } else { None };
        let picture = match finished {
            Some(c) => {
                c.bind(t.renderer);
                c
            }
            None => {
                // The one it was working on, if any, isn't complete. This one costs a whole picture in one go, but only when the user
                // changes the wallpaper twice within a moment, or for a light shader.
                let Ok(c) = Canvas::new(t.renderer, self.buffer.0, self.buffer.1) else { return };
                draw(t.renderer, t.look, t.values, &scene, self.buffer, self.density(), self.moment(), 0..self.buffer.1, self.cost);
                c
            }
        };
        if let Some((old, since)) = &self.ghost {
            t.renderer.copy(old, self.buffer, ghost_alpha(*since));
        }
        self.drop_ghost(t);
        self.ghost = Some((picture, None));
        self.work = None;
        self.canvas_full = false;
        self.dirty = true;
    }

    /// Puts another scene on, or the same one with other settings. Call `remember` first for a soft change.
    pub fn show(&mut self, scene: Scene) {
        let same = self.scene.as_ref().is_some_and(|s| Rc::ptr_eq(&s.compiled, &scene.compiled));
        if !same {
            self.clock = scene.header().start();
            self.cost = scene.compiled.cost * self.buffer.0.max(1) as f64 * self.buffer.1.max(1) as f64 / 1e6;
            self.governor = Governor::default();
            (self.drawn, self.last) = (0, None);
        }
        self.scene = Some(scene);
        self.changed();
    }

    /// Plays the scene from its beginning, if it is one that plays once and has come to its end.
    pub fn again(&mut self, t: &mut Tools) {
        if self.end().is_none() && self.scene.as_ref().is_some_and(|s| s.header().once.is_some()) {
            self.remember(t);
            self.clock = 0.0;
            self.changed();
        }
    }

    /// Plays a scene over this one, once.
    pub fn play(&mut self, scene: Scene) {
        self.play = Some(Play { scene, clock: 0.0 });
    }

    fn play_on(&mut self, step: f64) {
        let Some(p) = &mut self.play else { return };
        p.clock += step;
        if p.scene.header().once.is_none_or(|end| p.clock >= end) {
            self.play = None;
            self.dirty = true;
        }
    }

    /// The values are other ones now. `t` still has the old ones, and `changed` the names of those that are different. The next picture shows what
    /// follows them, and that one comes when it would anyway: never sooner than the limit allows, and not while nobody sees it. A picture that moves
    /// gets there by and by. A still one fades if the step is a large one, but in a row of them only for the first, because each needs a whole picture
    /// of its own for that.
    pub fn values(&mut self, t: &mut Tools, changed: &[String], values: &BTreeMap<String, f32>, rules: Rules) {
        let Some(scene) = &self.scene else { return };
        let (change, to) = scene.numbers.plan(scene.header(), values, self.animated(rules));
        let change = if changed.iter().any(|name| scene.compiled.shader.uses(name)) { Change::Fade } else { change };
        if change == Change::Nothing {
            return;
        }
        let now = now();
        let since = self.heard.replace(now).map_or(Ns::MAX, |last| now - last);
        let seen = rules.refresh && self.waiting.is_none_or(|(_, since)| now - since < UNSEEN);
        if change == Change::Fade && since > ROW && seen {
            // Before they change: the picture as it was still needs the old ones.
            let dirty = self.dirty;
            self.remember(t);
            self.dirty = dirty;
        }
        let Some(scene) = &mut self.scene else { return };
        match change {
            // In a row of them each has the time until the next one. Otherwise it would begin again and again, and never get far.
            Change::Glide => scene.numbers.glide(to, since as f32 / 1e9),
            _ => scene.numbers.jump(to),
        }
        self.news = true;
    }

    /// What was drawn so far no longer fits.
    pub fn changed(&mut self) {
        self.work = None;
        self.cost_so_far = 0.0;
        self.canvas_full = false;
        self.dirty = true;
    }

    fn drop_ghost(&mut self, t: &Tools) {
        self.ghost.take().into_iter().for_each(|g| g.0.delete(t.renderer));
    }

    /// Hands the frame to the compositor.
    fn present(&mut self, t: &mut Tools) {
        let r = &t.renderer;
        unbind(r);
        if self.canvas_full
            && let Some(c) = &self.canvas
        {
            r.copy(c, self.buffer, 1.0);
        }
        if let Some((old, since)) = &mut self.ghost {
            since.get_or_insert_with(now);
            r.copy(old, self.buffer, ghost_alpha(*since));
        }
        if let Some(p) = &self.play {
            let moment = Moment { time: p.clock, ..self.moment() };
            r.draw_over(&p.scene.compiled.shader, &frame(t.look, t.values, &p.scene, self.buffer, self.density(), moment));
        }
        let now = now();
        // After a longer gap it stood still in between.
        self.drawn += self.last.replace(now).map_or(0, |last| (now - last).min(1000 * MS));
        self.seq += 1;
        self.waiting = Some((self.seq, now));
        self.stats.draws += 1;
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn swap(&self, egl: &Egl) -> Result<(), String> {
        let Some((_, surface)) = &self.window else { return Ok(()) };
        egl.api.swap_buffers(egl.display, *surface).map_err(|e| format!("eglSwapBuffers failed: {e}"))
    }

    /// Makes the window as big as it has to be.
    fn open_window(&mut self, t: &Tools, pixels_wide: i32) -> Result<(), String> {
        // Until the compositor names a scale, the monitor's pixels tell it. Otherwise the first frame is blurry.
        let guess = if pixels_wide > 0 { pixels_wide as f64 / self.logical.0 as f64 } else { 1.0 };
        let scale = self.scale.map_or(guess, |s| s as f64 / 120.0);
        let side = |n: u32| ((n as f64 * scale).round() * self.governor.scale()).round().max(1.0) as u32;
        let size = (side(self.logical.0), side(self.logical.1));
        let egl = t.egl;
        if self.window.is_none() {
            let window = wayland_egl::WlEglSurface::new(self.surface.id(), size.0 as i32, size.1 as i32).map_err(|e| e.to_string())?;
            // SAFETY: the surface lives longer than the window, which `close` destroys first.
            let surface = unsafe { egl.api.create_window_surface(egl.display, egl.config, window.ptr() as *mut _, None) };
            let surface = surface.map_err(|e| format!("eglCreateWindowSurface failed: {e}"))?;
            self.window = Some((window, surface));
            self.make_current(t)?;
            // Never let EGL wait for the compositor: a hidden monitor would stop the visible ones.
            egl.api.swap_interval(egl.display, 0).map_err(|e| format!("eglSwapInterval failed: {e}"))?;
        }
        self.make_current(t)?;
        if self.buffer != size {
            let area = |s: (u32, u32)| s.0 as f64 * s.1 as f64;
            let per_pixel =
                if self.buffer.0 > 0 { self.cost / area(self.buffer) } else { self.scene.as_ref().map_or(0.0, |s| s.compiled.cost / 1e6) };
            self.cost = per_pixel * area(size);
            if let Some((window, _)) = &self.window {
                window.resize(size.0 as i32, size.1 as i32, 0, 0);
            }
            self.buffer = size;
            self.canvas_full = false;
        }
        self.viewport.set_destination(self.logical.0 as i32, self.logical.1 as i32);
        Ok(())
    }

    fn make_current(&self, t: &Tools) -> Result<(), String> {
        let surface = self.window.as_ref().map(|w| w.1);
        t.egl.api.make_current(t.egl.display, surface, surface, Some(t.egl.context)).map_err(|e| format!("eglMakeCurrent failed: {e}"))
    }

    pub fn close(mut self, t: &mut Tools) {
        let _ = t.egl.api.make_current(t.egl.display, None, None, Some(t.egl.context));
        self.drop_ghost(t);
        self.canvas.take().into_iter().for_each(|c| c.delete(t.renderer));
        if let Some((window, surface)) = self.window.take() {
            let _ = t.egl.api.destroy_surface(t.egl.display, surface);
            drop(window);
        }
        if let Some(f) = self.fraction {
            f.destroy();
        }
        self.viewport.destroy();
        self.layer.destroy();
        self.surface.destroy();
    }
}

/// From 1 to 0, slow at both ends.
fn ghost_alpha(since: Option<Ns>) -> f32 {
    let t = since.map_or(0.0, |since| (now() - since) as f32 / FADE as f32).clamp(0.0, 1.0);
    // Below 1 from the start: at exactly 1 the copy would replace the new picture instead of covering it.
    (1.0 - t * t * (3.0 - 2.0 * t)).min(0.999)
}

fn unbind(r: &Renderer) {
    // SAFETY: the context is current.
    unsafe { glow::HasContext::bind_framebuffer(&r.gl, glow::FRAMEBUFFER, None) }
}

fn frame<'a>(
    look: &'a Look,
    values: &'a BTreeMap<String, f32>,
    scene: &'a Scene,
    (width, height): (u32, u32),
    scale: f32,
    Moment { time, date, pointer }: Moment,
) -> Frame<'a> {
    Frame { width, height, time, date, scale, look, params: scene.numbers.now(), values, photo: scene.compiled.photo.as_ref(), pointer }
}

/// Draws rows of a scene into the bound framebuffer, in jobs of about `STRIP` milliseconds.
#[expect(clippy::too_many_arguments)]
fn draw(
    r: &Renderer,
    look: &Look,
    values: &BTreeMap<String, f32>,
    scene: &Scene,
    size: (u32, u32),
    scale: f32,
    moment: Moment,
    rows: std::ops::Range<u32>,
    cost: f64,
) {
    let whole = Part { x: 0, y: 0, width: size.0, height: size.1 };
    r.begin(&scene.compiled.shader, &frame(look, values, scene, size, scale, moment), whole, false);
    let step = ((size.1 as f64 * STRIP / cost.max(0.1)) as u32).max(1);
    let mut y = rows.start;
    while y < rows.end {
        r.rows(whole, y, step.min(rows.end - y));
        y += step;
        // SAFETY: the context is current.
        unsafe { glow::HasContext::flush(&r.gl) };
    }
}
