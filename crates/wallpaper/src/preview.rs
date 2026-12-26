//! Draws a moving picture for the launcher's window, which asks for each frame: see `launcher_shader::preview`.
use launcher_shader::dmabuf::{Buffer, Maker, open};
use launcher_shader::preview::{Ask, EVERY_SCENE, Gone, Scene, Tell, Wire};
use launcher_shader::{Canvas, Frame, Gallery, Look, Part, Photo, Pointer, Renderer, START, Shader, Source, Studio, date, photo, thumbs};
use rustix::fs::MemfdFlags;
use std::fs::File;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The largest side. A preview is smaller than a window.
const MAX: u32 = 4096;
/// A preview may use this share of the graphics card.
const SHARE: f64 = 0.4;
/// Someone who moves on to another shader within this time only gets its small picture. Longer than a held key takes to repeat.
const BROWSING: Duration = Duration::from_millis(60);
/// Seconds between the end of one that plays only once and its next beginning.
const PAUSE: f64 = 1.0;

struct Compiled {
    source: Source,
    photo_file: Option<PathBuf>,
    shader: Shader,
    photo: Option<Photo>,
    /// Milliseconds for a picture of the size it was compiled for.
    cost: f64,
}

impl Compiled {
    fn delete(self, r: &Renderer) {
        r.delete(self.shader);
        self.photo.into_iter().for_each(|p| r.delete_photo(p));
    }
}

/// The two pictures the window sees, and the one that is drawn.
struct Pictures {
    canvas: Canvas,
    shared: [(Buffer, Option<Canvas>); 2],
    next: usize,
}

struct Preview {
    studio: Studio,
    /// None: pixels in shared memory.
    maker: Option<Maker>,
    wire: Wire,
    compiled: Option<Compiled>,
    pictures: Option<Pictures>,
    /// Animation time, and when it was last moved on.
    clock: (f64, Instant),
}

pub fn run(pixels: bool) -> Result<(), String> {
    let socket = std::io::stdin().as_fd().try_clone_to_owned().map_err(|e| e.to_string())?;
    let mut wire = Wire::new(UnixStream::from(socket));
    let studio = Studio::new().and_then(|s| Ok((if pixels { None } else { Some(Maker::new(&s.egl)?) }, s)));
    let (maker, studio) = match studio {
        Ok(s) => s,
        Err(e) => {
            let _ = wire.send(&Tell::Problem(e.clone(), EVERY_SCENE), &[]);
            return Err(e);
        }
    };
    let mut p = Preview { studio, maker, wire, compiled: None, pictures: None, clock: (START, Instant::now()) };
    while p.turn().is_ok() {
        if p.studio.egl.lost() {
            let e = "The graphics card was reset";
            let _ = p.wire.send(&Tell::Problem(e.into(), EVERY_SCENE), &[]);
            return Err(e.into());
        }
    }
    Ok(())
}

impl Preview {
    /// Waits for a scene, then draws it until another one comes.
    fn turn(&mut self) -> Result<(), Gone> {
        let (mut scene, mut number) = loop {
            if let Some(new) = self.newer(Duration::from_secs(3600))? {
                break new;
            }
        };
        loop {
            // Only the last of several counts: the user is moving a slider, or browsing.
            while let Some(newer) = self.newer(Duration::ZERO)? {
                (scene, number) = newer;
            }
            if self.small(&mut scene, number)
                && let Some(newer) = self.newer(BROWSING)?
            {
                (scene, number) = newer;
                continue;
            }
            let every = match self.prepare(&mut scene).and_then(|every| self.draw(&scene).map(|()| every)) {
                Ok(every) => every,
                Err(e) => return self.wire.send(&Tell::Problem(e, number), &[]),
            };
            let shown = self.pictures.as_ref().map_or(0, |p| 1 - p.next);
            self.wire.send(&Tell::Frame(shown, number), &[])?;
            // The next one: when the window wants it and it is due.
            let due = every.map(|e| self.clock.1 + e);
            let mut wanted = false;
            loop {
                let wait = due.filter(|_| wanted).map(|d| d.saturating_duration_since(Instant::now()));
                match self.wire.receive(wait)? {
                    Some(Ask::Show(newer, n)) => {
                        self.wire.send(&Tell::Taken(n), &[])?;
                        (scene, number) = (newer, n);
                        break;
                    }
                    Some(Ask::Next) => wanted = true,
                    None => break,
                }
            }
        }
    }

    /// The next scene, if one comes in this time.
    fn newer(&mut self, limit: Duration) -> Result<Option<(Box<Scene>, u64)>, Gone> {
        let until = Instant::now() + limit;
        loop {
            match self.wire.receive(Some(until.saturating_duration_since(Instant::now())))? {
                Some(Ask::Show(scene, number)) => {
                    // Without this the launcher takes the process for stuck, and it keeps the next scene until it hears it.
                    self.wire.send(&Tell::Taken(number), &[])?;
                    return Ok(Some((scene, number)));
                }
                Some(Ask::Next) => {}
                None => return Ok(None),
            }
        }
    }

    /// The shader and the photo, with the size within its limits.
    fn source(&self, scene: &mut Scene) -> Result<(Source, Option<PathBuf>), String> {
        (scene.width, scene.height) = (scene.width.clamp(1, MAX), scene.height.clamp(1, MAX));
        let source = match &scene.text {
            Some(text) => Source { name: scene.shader.clone(), text: text.clone(), path: None, builtin: false },
            None => {
                // A card of a page has only one text for both: "rain photo:/path/to/picture.jpg".
                if let Some((shader, photo)) = scene.shader.split_once(" photo:") {
                    (scene.photo, scene.shader) = (Some(photo.into()), shader.into());
                }
                Gallery::default().find(&scene.shader)?
            }
        };
        let photo_file = photo::chosen(&scene.shader, scene.photo.as_deref());
        Ok((source, photo_file))
    }

    fn is_compiled(&self, source: &Source, photo_file: &Option<PathBuf>) -> bool {
        self.compiled.as_ref().is_some_and(|c| c.source == *source && c.photo_file == *photo_file)
    }

    /// Compiles the shader and makes the buffers, where the last scene had others. Returns the time between two frames, None for a still.
    fn prepare(&mut self, scene: &mut Scene) -> Result<Option<Duration>, String> {
        let (source, photo_file) = self.source(scene)?;
        let size = (scene.width, scene.height);
        if !self.is_compiled(&source, &photo_file) {
            let r = &self.studio.renderer;
            if let Some(old) = self.compiled.take() {
                old.delete(r);
            }
            // A lost message doesn't matter: whoever reads next notices it.
            let _ = self.wire.send(&Tell::Compiling, &[]);
            let shader = r.compile(&source)?;
            let mut c = Compiled { source, photo_file, shader, photo: None, cost: 0.0 };
            let look = Look::from(&scene.theme);
            let ready = photo::load_for(r, &c.shader, c.photo_file.as_deref(), 2 * size.0.max(size.1)).and_then(|photo| {
                c.photo = photo;
                r.cost(&c.shader, &frame(scene, &look, &c, c.shader.header.moment()))
            });
            match ready {
                Ok(cost) => c.cost = cost,
                Err(e) => {
                    c.delete(r);
                    return Err(e);
                }
            }
            self.clock = (c.shader.header.start(), Instant::now());
            self.compiled = Some(c);
        }
        self.buffers(size)?;
        let c = self.compiled.as_ref().unwrap();
        let fps = (scene.fps as f64).min(c.shader.header.fps.unwrap_or(f64::MAX)).min(SHARE * 1000.0 / c.cost.max(0.001));
        Ok((c.shader.animated && scene.fps > 0.0 && fps.is_finite()).then(|| Duration::from_secs_f64(1.0 / fps.max(0.1))))
    }

    /// Shows the picture from the list before a new shader, which can take half a second to compile. False if there is none, or something is
    /// wrong, which the shader itself will say. Only for a window that takes pixels.
    fn small(&mut self, scene: &mut Scene, number: u64) -> bool {
        let mut show = || {
            let (source, photo_file) = self.source(scene).ok()?;
            if self.maker.is_some() || photo_file.is_some() || self.is_compiled(&source, &photo_file) {
                return None;
            }
            let size = (scene.width, scene.height);
            let mut pixels = thumbs::pixels(&source, &Look::from(&scene.theme), size)?;
            self.buffers(size).ok()?;
            let p = self.pictures.as_mut()?;
            write(&p.shared[p.next].0, &mut pixels).ok()?;
            self.wire.send(&Tell::Frame(p.next, number), &[]).ok()?;
            p.next = 1 - p.next;
            Some(())
        };
        show().is_some()
    }

    /// Makes the buffers and tells the window, if the last ones had another size.
    fn buffers(&mut self, size: (u32, u32)) -> Result<(), String> {
        let r = &self.studio.renderer;
        if self.pictures.as_ref().is_none_or(|p| (p.canvas.width, p.canvas.height) != size) {
            if let Some(old) = self.pictures.take() {
                old.canvas.delete(r);
                old.shared.into_iter().filter_map(|s| s.1).for_each(|c| c.delete(r));
            }
            let canvas = Canvas::new(r, size.0, size.1)?;
            let shared = || -> Result<(Buffer, Option<Canvas>), String> {
                match &self.maker {
                    Some(m) => {
                        let b = m.make(size.0, size.1)?;
                        let canvas = open(&self.studio.egl, r, &b, size.0, size.1)?;
                        Ok((b, Some(canvas)))
                    }
                    None => Ok((memory(size.0 * size.1 * 4, size.0 * 4).map_err(|e| format!("No shared memory: {e}"))?, None)),
                }
            };
            let shared = [shared()?, shared()?];
            let layout = [&shared[0].0, &shared[1].0].map(|b| (b.modifier, b.stride, b.offset));
            let files = [shared[0].0.fd.as_fd(), shared[1].0.fd.as_fd()];
            let _ = self.wire.send(&Tell::Buffers { width: size.0, height: size.1, layout }, &files);
            self.pictures = Some(Pictures { canvas, shared, next: 0 });
        }
        Ok(())
    }

    fn draw(&mut self, scene: &Scene) -> Result<(), String> {
        let (r, c) = (&self.studio.renderer, self.compiled.as_ref().unwrap());
        let p = self.pictures.as_mut().unwrap();
        // After a pause it goes on where it was.
        let now = Instant::now();
        self.clock = (self.clock.0 + (now - self.clock.1).as_secs_f64().min(0.25), now);
        // One that plays only once begins again after a moment, for as long as somebody looks.
        if c.shader.header.once.is_some_and(|all| self.clock.0 > all + PAUSE) {
            self.clock.0 = 0.0;
        }
        let look = Look::from(&scene.theme);
        let frame = frame(scene, &look, c, if scene.fps > 0.0 { self.clock.0 } else { c.shader.header.moment() });
        p.canvas.bind(r);
        r.draw_gently(&c.shader, &frame, Part { x: 0, y: 0, width: frame.width, height: frame.height }, false)?;
        match &p.shared[p.next] {
            (_, Some(shared)) => {
                p.canvas.flip_into(r, shared);
                // Vulkan doesn't wait for GL, so the picture has to be complete when the window hears of it.
                if !r.finish(Duration::from_secs(2)) {
                    return Err("The graphics card doesn't answer".into());
                }
            }
            (b, None) => {
                write(b, &mut p.canvas.read(r, frame.height))?;
            }
        }
        p.next = 1 - p.next;
        Ok(())
    }
}

fn frame<'a>(scene: &'a Scene, look: &'a Look, c: &'a Compiled, time: f64) -> Frame<'a> {
    Frame {
        width: scene.width,
        height: scene.height,
        time,
        date: date(None),
        scale: scene.scale,
        look,
        params: &scene.params,
        values: &scene.values,
        photo: c.photo.as_ref(),
        pointer: Pointer::default(),
    }
}

/// From red, green, blue, alpha to the order the window wants.
fn write(to: &Buffer, pixels: &mut [u8]) -> Result<(), String> {
    pixels.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
    let file = to.fd.try_clone().map(File::from);
    file.and_then(|f| f.write_all_at(pixels, 0)).map_err(|e| e.to_string())
}

fn memory(size: u32, stride: u32) -> std::io::Result<Buffer> {
    let fd: OwnedFd = rustix::fs::memfd_create("preview", MemfdFlags::CLOEXEC)?;
    rustix::fs::ftruncate(&fd, size as u64)?;
    Ok(Buffer { fd, modifier: 0, stride, offset: 0 })
}
