//! Compiles shaders and draws them into whatever framebuffer is bound, or into a `Canvas`.
use crate::guard::{ALL, count, prelude, verify};
use crate::header::NO_PAGE;
use crate::preprocess::{Joined, Word, write};
use crate::tokens::{declared, tokens};
use crate::{Header, Look, Source, agsl, careful, check};
use glow::HasContext;
use launcher_core::{entry::clean, theme::Theme};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

const TIME_ELAPSED: u32 = 0x88BF;
const GPU_DISJOINT: u32 = 0x8FBB;
/// The longest single job for the graphics card, about. Other programs, the compositor too, wait while one runs.
const JOB: Duration = Duration::from_millis(8);

/// A compiled shader. Dropping it does not free the program: hand it back with `Renderer::delete`.
pub struct Shader {
    pub name: String,
    pub header: Header,
    /// False when every frame would look the same, so one is enough.
    pub animated: bool,
    /// The picture depends on the date or the hour, so a still one goes stale slowly.
    pub uses_date: bool,
    pub uses_photo: bool,
    pub uses_pointer: bool,
    /// It also asks how long ago the pointer moved, so the picture changes for a while after that.
    pub uses_pointer_age: bool,
    /// The most steps one pixel can take, as `guard` counts them. 0: tested, so nobody counts.
    pub most: f64,
    program: glow::Program,
    uniforms: HashMap<String, (glow::UniformLocation, u32)>,
}

impl Shader {
    /// Whether a change of this live value changes the picture.
    pub fn follows(&self, value: &str, chosen: &BTreeMap<String, f32>) -> bool {
        self.uniforms.contains_key(value)
            || self.header.params.iter().any(|p| !chosen.contains_key(&p.id) && p.follow.as_ref().is_some_and(|f| f.0 == value))
    }
}

/// A photo on the graphics card. Hand it back with `Renderer::delete_photo`.
pub struct Photo {
    texture: glow::Texture,
    pub size: (u32, u32),
}

/// The user's pointer over the picture. Positions are pixels from the bottom left, as `gl_FragCoord` counts them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pointer {
    /// Where it was last.
    pub at: Option<[f32; 2]>,
    /// Seconds since then.
    pub age: f32,
    pub pressed: bool,
    /// For Shadertoy's `iMouse`: where it was pulled to with the button held, where the button went down, and whether that was just now.
    pub pulled: [f32; 2],
    pub clicked: [f32; 2],
    pub just_clicked: bool,
}

/// What one picture depends on, apart from the shader.
pub struct Frame<'a> {
    pub width: u32,
    pub height: u32,
    /// Animation time in seconds.
    pub time: f64,
    /// Year, month from 1, day, seconds since midnight.
    pub date: [f32; 4],
    /// Pixels for one point of the desktop's own measure: 1.25 on a monitor at 125%.
    pub scale: f32,
    pub look: &'a Look,
    /// Values the user picked. The other parameters follow a live value, or keep their default.
    pub params: &'a BTreeMap<String, f32>,
    pub values: &'a BTreeMap<String, f32>,
    pub photo: Option<&'a Photo>,
    pub pointer: Pointer,
}

/// The part of a picture that the bound framebuffer holds, counted from the bottom left, as OpenGL does.
#[derive(Clone, Copy)]
pub struct Part {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

pub struct Renderer {
    pub gl: glow::Context,
    vertex: glow::Shader,
    copy: glow::Program,
    copy_alpha: Option<glow::UniformLocation>,
    copy_size: Option<glow::UniformLocation>,
    has_timer: bool,
    idle_queries: Vec<glow::Query>,
    pending_queries: VecDeque<glow::Query>,
    /// How much of the shader at work goes into one job at most.
    rows_at_once: Cell<u32>,
}

impl Renderer {
    pub fn new(gl: glow::Context) -> Result<Renderer, String> {
        // SAFETY: here and below, the context this belongs to is current on this thread, and all objects are its own or shared with it.
        unsafe {
            let vertex = gl.create_shader(glow::VERTEX_SHADER)?;
            gl.shader_source(vertex, "#version 300 es\nin vec2 a;void main(){gl_Position=vec4(a,0.,1.);}");
            gl.compile_shader(vertex);
            // One triangle that covers the whole picture.
            let vao = gl.create_vertex_array()?;
            gl.bind_vertex_array(Some(vao));
            let buffer = gl.create_buffer()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            let corners: Vec<u8> = [-1f32, -1., 3., -1., -1., 3.].iter().flat_map(|f| f.to_ne_bytes()).collect();
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &corners, glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 0, 0);
            // Unit 0 is `content`, what lies under a shader in Kolahal: nothing here. Unit 1 is the photo, empty until there is one.
            let empty = gl.create_texture()?;
            for unit in [glow::TEXTURE1, glow::TEXTURE0] {
                gl.active_texture(unit);
                gl.bind_texture(glow::TEXTURE_2D, Some(empty));
            }
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                1,
                1,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&[0; 4])),
            );
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
            gl.disable(glow::DITHER);
            let has_timer = gl.supported_extensions().contains("GL_EXT_disjoint_timer_query");
            let copy = link(&gl, vertex, COPY).map_err(|e| format!("The driver refused a plain shader: {e}"))?;
            gl.use_program(Some(copy));
            gl.uniform_1_i32(gl.get_uniform_location(copy, "picture").as_ref(), 2);
            let (copy_alpha, copy_size) = (gl.get_uniform_location(copy, "alpha"), gl.get_uniform_location(copy, "size"));
            Ok(Renderer {
                gl,
                vertex,
                copy,
                copy_alpha,
                copy_size,
                has_timer,
                idle_queries: vec![],
                pending_queries: VecDeque::new(),
                rows_at_once: Cell::new(1),
            })
        }
    }

    pub fn driver(&self) -> String {
        unsafe { format!("{}, {}", self.gl.get_parameter_string(glow::RENDERER), self.gl.get_parameter_string(glow::VERSION)) }
    }

    pub fn max_size(&self) -> u32 {
        // MAX_VIEWPORT_DIMS is two numbers: asking for it with `get_parameter_i32` overwrites the stack.
        let mut viewport = [0; 2];
        unsafe {
            self.gl.get_parameter_i32_slice(glow::MAX_VIEWPORT_DIMS, &mut viewport);
            self.gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE).min(viewport[0]).min(viewport[1]) as u32
        }
    }

    /// The error names the file, line and column, and shows the line.
    pub fn compile(&self, source: &Source) -> Result<Shader, String> {
        self.compile_with(source, ALL)
    }

    /// See `guard_with`.
    pub fn compile_with(&self, source: &Source, small: f64) -> Result<Shader, String> {
        let header = source.header();
        if header.needs_page {
            return Err(format!("{}: {NO_PAGE}", source.name));
        }
        let Ready { full, most, ours, renamed } = careful(|| ready(source, &header, small))?;
        // Both get this text, and nobody reads the file again: it can't be exchanged after it was tried.
        if check::ALWAYS.load(Relaxed) {
            check::check(ours.as_ref().unwrap_or(source)).map_err(|e| if ours.is_some() { in_the_file(source, &e) } else { e })?;
        }
        let gl = &self.gl;
        unsafe {
            let program = link(gl, self.vertex, &full).map_err(|log| readable(source, &log))?;
            let mut uniforms = HashMap::new();
            for i in 0..gl.get_program_parameter_i32(program, glow::ACTIVE_UNIFORMS) as u32 {
                if let Some(u) = gl.get_active_uniform(program, i)
                    && let Some(location) = gl.get_uniform_location(program, &u.name)
                {
                    let name = renamed.iter().find(|r| r.0 == u.name).map(|r| r.1.clone());
                    uniforms.insert(name.unwrap_or(u.name), (location, u.utype));
                }
            }
            gl.use_program(Some(program));
            if let Some((location, glow::SAMPLER_2D)) = uniforms.get("photo") {
                gl.uniform_1_i32(Some(location), 1);
            }
            // The driver drops uniforms that don't change the picture, so this can't be fooled by a comment.
            let has = |name| uniforms.contains_key(name);
            let uses_pointer_age = has("pointerAge") || has("touchAge");
            Ok(Shader {
                name: source.name.clone(),
                header,
                animated: has("time"),
                uses_date: has("date"),
                uses_photo: has("photo"),
                uses_pointer_age,
                uses_pointer: uses_pointer_age || ["pointer", "touch", "pressed", "_mouse"].into_iter().any(has),
                most,
                program,
                uniforms,
            })
        }
    }

    pub fn delete(&self, shader: Shader) {
        unsafe { self.gl.delete_program(shader.program) }
    }

    /// `pixels` are RGBA, top row first.
    pub fn photo(&self, pixels: &[u8], size: (u32, u32)) -> Result<Photo, String> {
        assert_eq!(pixels.len(), size.0 as usize * size.1 as usize * 4);
        let gl = &self.gl;
        unsafe {
            let texture = gl.create_texture()?;
            gl.active_texture(glow::TEXTURE2);
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            let data = glow::PixelUnpackData::Slice(Some(pixels));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                size.0 as i32,
                size.1 as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                data,
            );
            // Smaller copies of it, down to one pixel: the cheap way to a soft blur.
            gl.generate_mipmap(glow::TEXTURE_2D);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            gl.active_texture(glow::TEXTURE0);
            if gl.get_error() == glow::OUT_OF_MEMORY {
                gl.delete_texture(texture);
                return Err("The graphics card has no room for this photo".into());
            }
            Ok(Photo { texture, size })
        }
    }

    pub fn delete_photo(&self, photo: Photo) {
        unsafe { self.gl.delete_texture(photo.texture) }
    }

    /// Gets a shader ready to draw one part of a picture into the bound framebuffer. Then call `rows` for all of it, in as many
    /// pieces as you like. Over the theme's background colour, or with the shader's own alpha when `transparent`.
    pub fn begin(&self, shader: &Shader, frame: &Frame, part: Part, transparent: bool) {
        self.rows_at_once.set((WORK / (shader.most * part.width as f64)).clamp(1.0, 1e6) as u32);
        let gl = &self.gl;
        let set = |name: &str, v: &[f32]| {
            let Some((location, kind)) = shader.uniforms.get(name) else { return };
            unsafe {
                match (*kind, v) {
                    (glow::INT | glow::BOOL, [x, ..]) => gl.uniform_1_i32(Some(location), *x as i32),
                    (glow::FLOAT, [x, ..]) => gl.uniform_1_f32(Some(location), *x),
                    (glow::FLOAT_VEC2, [x, y, ..]) => gl.uniform_2_f32(Some(location), *x, *y),
                    (glow::FLOAT_VEC3, [x, y, z, ..]) => gl.uniform_3_f32(Some(location), *x, *y, *z),
                    (glow::FLOAT_VEC4, [x, y, z, w]) => gl.uniform_4_f32(Some(location), *x, *y, *z, *w),
                    _ => {} // A type the host doesn't offer under that name stays 0.
                }
            }
        };
        let (w, h) = (frame.width as f32, frame.height as f32);
        unsafe {
            gl.use_program(Some(shader.program));
            if let Some(p) = frame.photo {
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(p.texture));
                gl.active_texture(glow::TEXTURE0);
            }
            gl.viewport(0, 0, part.width as i32, part.height as i32);
            // Mains and a full battery, for who doesn't say anything else, such as a preview.
            set("battery", &[100.0]);
            set("charging", &[1.0]);
            // First, so that anything else with the same name wins.
            for (name, v) in frame.values {
                set(name, &[*v]);
            }
            set("_offset", &[part.x as f32, part.y as f32]);
            set("sk_height", &[h]);
            set("resolution", &[w, h]);
            let photo = frame.photo.map_or((1, 1), |p| p.size);
            set("photoSize", &[photo.0 as f32, photo.1 as f32]);
            // Kolahal's page of text: how large a letter is, how many there are, and where the first one begins.
            let (cell, grid) = ([h / 60.0, h / 30.0], [(w / (h / 60.0)).floor(), 30.0]);
            set("cell", &cell);
            set("grid", &grid);
            set("origin", &[(w - grid[0] * cell[0]) / 2.0, 0.0]);
            set("time", &[frame.time as f32]);
            set("scale", &[frame.scale]);
            set("dark", &[frame.look.dark]);
            set("wallpaper", &[1.0]);
            let p = &frame.pointer;
            let (at, age) = p.at.map_or(([-1.0; 2], 99.0), |at| (at, p.age));
            set("pointer", &at);
            set("pointerAge", &[age]);
            set("pressed", &[p.pressed as u8 as f32]);
            let sign = |on: bool| if on { 1.0 } else { -1.0 };
            set("_mouse", &[p.pulled[0], p.pulled[1], p.clicked[0] * sign(p.pressed), p.clicked[1] * sign(p.just_clicked)]);
            // Kolahal counts from the top.
            set("touch", &[at[0], if p.at.is_some() { h - at[1] } else { -1.0 }]);
            set("touchAge", &[age]);
            set("date", &frame.date);
            for (name, color) in Theme::COLOURS.iter().zip(&frame.look.colors) {
                set(name, color);
            }
            set("link", &frame.look.colors[8]);
            for p in &shader.header.params {
                let live = || p.follow.as_ref().and_then(|(name, factor)| Some(frame.values.get(name)? * factor));
                let value = frame.params.get(&p.id).copied().or_else(live).filter(|v| v.is_finite()).unwrap_or(p.default);
                set(&p.id, &[value.clamp(p.min, p.max)]);
            }
            if transparent {
                gl.disable(glow::BLEND);
            } else {
                // Shaders return premultiplied colour.
                let [r, g, b, a] = frame.look.colors[0];
                gl.clear_color(r, g, b, a);
                gl.enable(glow::BLEND);
                gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            }
            gl.enable(glow::SCISSOR_TEST);
        }
    }

    /// Draws rows `y..y + rows` of the part, across its whole width. In several jobs, if a shader that is quick now could take long later.
    pub fn rows(&self, part: Part, y: u32, rows: u32) {
        let (mut from, end) = (y, y + rows);
        while from < end {
            let n = self.rows_at_once.get().min(end - from);
            self.area(0, from, part.width, n);
            from += n;
            if from < end {
                unsafe { self.gl.flush() };
            }
        }
    }

    fn area(&self, x: u32, y: u32, width: u32, height: u32) {
        unsafe {
            self.gl.scissor(x as i32, y as i32, width as i32, height as i32);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
            self.gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
    }

    pub fn draw(&self, shader: &Shader, frame: &Frame, transparent: bool) {
        let all = Part { x: 0, y: 0, width: frame.width, height: frame.height };
        self.begin(shader, frame, all, transparent);
        self.rows(all, 0, all.height);
    }

    /// The same in strips that take a few milliseconds each, and waits for it. Other programs have their turn in between.
    pub fn draw_gently(&self, shader: &Shader, frame: &Frame, part: Part, transparent: bool) -> Result<(), String> {
        self.begin(shader, frame, part, transparent);
        let (mut y, mut step) = (0, 16);
        while y < part.height {
            let (start, n) = (Instant::now(), step.min(part.height - y));
            self.rows(part, y, n);
            if !self.finish(Duration::from_secs(8)) {
                return Err(format!("{} took too long, or the graphics card was reset", shader.name));
            }
            // Grow or shrink the strips so that each takes about the same time.
            let fit = n as f64 * JOB.as_secs_f64() / start.elapsed().as_secs_f64();
            step = (fit as u32).clamp((n / 2).max(1), n * 2);
            y += n;
        }
        Ok(())
    }

    /// Copies a canvas over the bound framebuffer, stretched to `size`. With an `alpha` below 1 what is there shows through.
    pub fn copy(&self, canvas: &Canvas, size: (u32, u32), alpha: f32) {
        let gl = &self.gl;
        unsafe {
            gl.use_program(Some(self.copy));
            gl.uniform_1_f32(self.copy_alpha.as_ref(), alpha);
            gl.uniform_2_f32(self.copy_size.as_ref(), size.0 as f32, size.1 as f32);
            gl.active_texture(glow::TEXTURE2);
            gl.bind_texture(glow::TEXTURE_2D, Some(canvas.texture));
            gl.active_texture(glow::TEXTURE0);
            gl.viewport(0, 0, size.0 as i32, size.1 as i32);
            gl.disable(glow::SCISSOR_TEST);
            if alpha < 1.0 {
                gl.enable(glow::BLEND);
                gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
            } else {
                gl.disable(glow::BLEND);
            }
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
    }

    /// Waits until the graphics card has done everything. False when that takes longer than `limit`.
    pub fn finish(&self, limit: Duration) -> bool {
        unsafe {
            let Ok(fence) = self.gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0) else { return false };
            // One call can wait for two seconds at most.
            let (mut done, start) = (false, Instant::now());
            while !done && start.elapsed() < limit {
                let step = limit.saturating_sub(start.elapsed()).min(Duration::from_secs(1));
                let state = self.gl.client_wait_sync(fence, glow::SYNC_FLUSH_COMMANDS_BIT, step.as_nanos() as i32);
                if state == glow::WAIT_FAILED {
                    break;
                }
                done = state != glow::TIMEOUT_EXPIRED;
            }
            self.gl.delete_sync(fence);
            done
        }
    }

    /// Milliseconds the graphics card needs for one whole picture, guessed from small patches of it. Starts with a single pixel, so
    /// that a shader which takes forever is found out while it can do the least harm.
    pub fn cost(&self, shader: &Shader, frame: &Frame) -> Result<f64, String> {
        const PATCH: u32 = 128;
        /// Below this the measurement says more about the driver than about the shader.
        const CLEAR: f64 = 4.0;
        const LIMIT: f64 = 3000.0;
        let too_slow = |ms: f64| {
            let time = if ms < 60_000.0 { format!("{:.0} seconds", ms / 1000.0) } else { "minutes".into() };
            format!("{} is too slow for this computer: one picture would take {time}", shader.name)
        };
        let canvas = Canvas::new(self, PATCH, PATCH)?;
        // Five patches spread over the picture, or only a part of the first.
        let query = if self.has_timer { unsafe { self.gl.create_query().ok() } } else { None };
        let measure = |spots: usize, side: u32| -> Result<f64, String> {
            let start = Instant::now();
            if let Some(q) = query {
                unsafe { self.gl.begin_query(TIME_ELAPSED, q) };
            }
            for (x, y) in [(2, 2), (1, 1), (3, 1), (1, 3), (3, 3)].into_iter().take(spots) {
                let at = |n: u32, size: u32| (size * n / 4).saturating_sub(side / 2);
                self.begin(shader, frame, Part { x: at(x, frame.width), y: at(y, frame.height), width: PATCH, height: PATCH }, false);
                self.area(0, 0, side, side);
            }
            if query.is_some() {
                unsafe { self.gl.end_query(TIME_ELAPSED) };
            }
            if !self.finish(Duration::from_secs(4)) {
                return Err(too_slow(f64::MAX));
            }
            // The graphics card's own clock leaves out most of the time other programs had it.
            let gpu = query.map(|q| unsafe { self.gl.get_query_parameter_u64(q, glow::QUERY_RESULT) as f64 / 1e6 });
            let wall = start.elapsed().as_secs_f64() * 1000.0;
            Ok(gpu.filter(|g| *g > 0.0).map_or(wall, |g| g.min(wall)))
        };
        let result = (|| {
            // The first draw also finishes the machine code, which may take a while.
            measure(1, 1)?;
            for side in [8, 32, PATCH] {
                let whole = |ms: f64| ms * frame.width as f64 * frame.height as f64 / (5 * side * side) as f64;
                let mut ms = measure(5, side)?;
                // Another program may have had its turn in between.
                for _ in 0..2 {
                    if ms > CLEAR && whole(ms) > LIMIT {
                        ms = ms.min(measure(5, side)?);
                    }
                }
                if ms > CLEAR || side == PATCH {
                    return if whole(ms) > LIMIT { Err(too_slow(whole(ms))) } else { Ok(whole(ms)) };
                }
            }
            unreachable!("the last size always gives an answer")
        })();
        if let Some(q) = query {
            unsafe { self.gl.delete_query(q) };
        }
        canvas.delete(self);
        result
    }

    /// Runs `work` between two GPU timestamps, where the driver has them. Collect the results later with `gpu_times`, in the same order.
    /// True if there will be one.
    pub fn timed(&mut self, work: impl FnOnce(&Self)) -> bool {
        let query = if self.has_timer { self.idle_queries.pop().or_else(|| unsafe { self.gl.create_query().ok() }) } else { None };
        let Some(q) = query else {
            work(self);
            return false;
        };
        unsafe { self.gl.begin_query(TIME_ELAPSED, q) };
        work(self);
        unsafe { self.gl.end_query(TIME_ELAPSED) };
        self.pending_queries.push_back(q);
        true
    }

    /// GPU time of finished `timed` calls, oldest first, `None` where the driver says the clock was disturbed.
    pub fn gpu_times(&mut self) -> Vec<Option<Duration>> {
        let mut out = vec![];
        while let Some(&q) = self.pending_queries.front() {
            unsafe {
                if self.gl.get_query_parameter_u32(q, glow::QUERY_RESULT_AVAILABLE) == 0 {
                    break;
                }
                let ns = self.gl.get_query_parameter_u64(q, glow::QUERY_RESULT);
                out.push((self.gl.get_parameter_i32(GPU_DISJOINT) == 0).then_some(Duration::from_nanos(ns)));
            }
            self.idle_queries.extend(self.pending_queries.pop_front());
        }
        out
    }
}

/// A picture without a window.
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    framebuffer: glow::Framebuffer,
    texture: glow::Texture,
}

impl Canvas {
    /// Creates the picture and binds it, so the next `draw` goes there.
    pub fn new(r: &Renderer, width: u32, height: u32) -> Result<Canvas, String> {
        let max = r.max_size();
        if width == 0 || height == 0 || width > max || height > max {
            return Err(format!("{width}x{height} is outside what this graphics card can draw (1 to {max} on each side)"));
        }
        unsafe {
            let gl = &r.gl;
            let texture = gl.create_texture()?;
            gl.active_texture(glow::TEXTURE2);
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, width as i32, height as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            gl.active_texture(glow::TEXTURE0);
            Canvas::around(r, texture, width, height)
        }
    }

    /// Takes over a texture, and binds it to be drawn into.
    pub(crate) fn around(r: &Renderer, texture: glow::Texture, width: u32, height: u32) -> Result<Canvas, String> {
        unsafe {
            let framebuffer = r.gl.create_framebuffer()?;
            r.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            r.gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
            let canvas = Canvas { width, height, framebuffer, texture };
            match r.gl.check_framebuffer_status(glow::FRAMEBUFFER) {
                glow::FRAMEBUFFER_COMPLETE => Ok(canvas),
                s => {
                    canvas.delete(r);
                    Err(format!("The graphics card can't make a {width}x{height} picture (status {s:#x})"))
                }
            }
        }
    }

    /// Copies it over another one of the same size, upside down: in OpenGL the first row is the bottom one, elsewhere the top one.
    pub fn flip_into(&self, r: &Renderer, other: &Canvas) {
        let (w, h) = (self.width as i32, self.height as i32);
        unsafe {
            r.gl.disable(glow::SCISSOR_TEST);
            r.gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.framebuffer));
            r.gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(other.framebuffer));
            r.gl.blit_framebuffer(0, 0, w, h, 0, h, w, 0, glow::COLOR_BUFFER_BIT, glow::NEAREST);
        }
    }

    pub fn bind(&self, r: &Renderer) {
        unsafe { r.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer)) }
    }

    /// The lowest `rows` rows as RGBA, the top one first.
    pub fn read(&self, r: &Renderer, rows: u32) -> Vec<u8> {
        let stride = self.width as usize * 4;
        let mut pixels = vec![0; stride * rows as usize];
        self.bind(r);
        let out = glow::PixelPackData::Slice(Some(&mut pixels));
        unsafe { r.gl.read_pixels(0, 0, self.width as i32, rows as i32, glow::RGBA, glow::UNSIGNED_BYTE, out) }
        // OpenGL's first row is the bottom one.
        let half = rows as usize / 2;
        let (top, bottom) = pixels.split_at_mut(stride * half);
        for (a, b) in top.chunks_exact_mut(stride).zip(bottom.chunks_exact_mut(stride).rev()) {
            a.swap_with_slice(b);
        }
        pixels
    }

    pub fn delete(self, r: &Renderer) {
        unsafe {
            r.gl.delete_framebuffer(self.framebuffer);
            r.gl.delete_texture(self.texture);
        }
    }
}

const COPY: &str = "#version 300 es\nprecision highp float;uniform sampler2D picture;uniform vec2 size;uniform float alpha;out vec4 o;\n\
void main(){o=vec4(texture(picture,gl_FragCoord.xy/size).rgb,alpha);}";

/// A linked program, or the driver's list of errors.
unsafe fn link(gl: &glow::Context, vertex: glow::Shader, source: &str) -> Result<glow::Program, String> {
    unsafe {
        let fragment = gl.create_shader(glow::FRAGMENT_SHADER)?;
        gl.shader_source(fragment, source);
        gl.compile_shader(fragment);
        if !gl.get_shader_compile_status(fragment) {
            let log = gl.get_shader_info_log(fragment);
            gl.delete_shader(fragment);
            return Err(log);
        }
        let program = gl.create_program()?;
        gl.attach_shader(program, vertex);
        gl.attach_shader(program, fragment);
        gl.bind_attrib_location(program, 0, "a");
        gl.link_program(program);
        gl.delete_shader(fragment);
        if !gl.get_program_link_status(program) {
            let log = gl.get_program_info_log(program);
            gl.delete_program(program);
            return Err(log);
        }
        Ok(program)
    }
}

/// What a shader can use without declaring it.
#[rustfmt::skip]
const OFFERED: [(&str, &str); 21] = [
    ("resolution", "vec2"), ("time", "float"), ("date", "vec4"), ("dark", "float"), ("scale", "float"), ("battery", "float"),
    ("photo", "sampler2D"), ("photoSize", "vec2"), ("bg", "vec4"), ("surface", "vec4"), ("fg", "vec4"), ("dim", "vec4"), ("accent", "vec4"),
    ("good", "vec4"), ("warn", "vec4"), ("error", "vec4"), ("info", "vec4"), ("pointer", "vec2"), ("pointerAge", "float"), ("pressed", "float"),
    ("_mouse", "vec4"),
];

/// Steps that the graphics card gets to do in one piece. Even a small one does 50 billion in a second, and the driver resets it after some
/// seconds without an end.
const WORK: f64 = 2e10;

/// Names from Shadertoy, so that many shaders from there work as they are.
const SHADERTOY: [(&str, &str); 5] =
    [("iTime", "time"), ("iGlobalTime", "time"), ("iResolution", "vec3(resolution,1.)"), ("iDate", "date"), ("iMouse", "_mouse")];

/// The photo at a point of the picture: it fills the screen, cropped from the middle.
const PHOTO_AT: &str = "vec4 photoAt(vec2 p){vec2 s=resolution/photoSize;vec2 q=(p-.5*resolution)/(max(s.x,s.y)*photoSize);\
return texture(photo,vec2(.5+q.x,.5-q.y));}";

/// Big images are made in pieces: this place counts from the corner of the whole picture.
const PLACE: (&str, &str) = ("gl_FragCoord", "(gl_FragCoord+vec4(_offset,0.,0.))");

struct Ready {
    /// For the driver.
    full: String,
    most: f64,
    /// The translation of a shader in Android's language. From there on it is one like any other: this is tried, counted and compiled.
    ours: Option<Source>,
    renamed: Vec<(String, String)>,
}

fn ready(source: &Source, header: &Header, small: f64) -> Result<Ready, String> {
    if source.builtin && source.text.starts_with("#version") {
        return Ok(Ready { full: offset(&source.text), most: 0.0, ours: None, renamed: vec![] });
    }
    if !source.is_agsl() {
        let (full, most) = complete(source, header, small)?;
        return Ok(Ready { full, most, ours: None, renamed: vec![] });
    }
    let t = agsl::translate(&source.text).map_err(|e| format!("{}: {e}", source.name))?;
    let ours = Source { name: source.name.clone(), text: t.text, path: None, builtin: false };
    // The settings are in it as uniforms already.
    let (full, most) = complete(&ours, &Header::default(), small)?;
    Ok(Ready { full, most, ours: Some(ours), renamed: t.renamed })
}

/// The text for the driver: with all that a shader leaves out, and with the budget in its loops. The guard counts the same words that are
/// written here, with those of the launcher among them, and nothing changes the text afterwards. The macros are gone by then.
fn complete(source: &Source, header: &Header, small: f64) -> Result<(String, f64), String> {
    let name = &source.name;
    let said = |e: String| format!("{name}: {e}");
    let joined = Joined::new(&source.text);
    let plain = joined.words(&[]).map_err(said)?;
    let texts: Vec<&str> = plain.iter().map(|w| w.text).collect();
    let version = plain.iter().find(|w| w.is_directive() && w.text.contains("version"));
    let (whole, own) = (version.is_some(), declared(&texts));
    if version.is_some_and(|v| tokens(v.text).get(2).is_none_or(|t| t.text != "300")) {
        return Err(said("only “#version 300 es” works here, or leave the line out".into()));
    }
    if !whole && !texts.contains(&"mainImage") {
        return Err(said("there is no “void mainImage(out vec4 color, in vec2 p)”, which draws the picture".into()));
    }
    let toys = SHADERTOY.iter().filter(|s| !whole && !own.contains(s.0));
    // On Shadertoy the alpha means nothing and is often left at 0.
    let alpha = if toys.clone().any(|s| texts.contains(&s.0)) { "vec4(c.rgb,1.)" } else { "c" };
    let macros: Vec<_> = toys.copied().chain([PLACE]).collect();
    let words = joined.words(&macros).map_err(said)?;

    let (mut head, mut foot) = (String::from("uniform highp vec2 _offset;"), String::new());
    if !whole {
        let used = |word: &str| words.iter().any(|w| w.text == word);
        let photo_at = if used("photoAt") && !own.contains("photoAt") { PHOTO_AT } else { "" };
        head += "precision highp float;precision highp int;precision highp sampler2D;out vec4 _o;";
        for (word, kind) in OFFERED.iter().filter(|o| (used(o.0) || photo_at.contains(o.0)) && !own.contains(o.0)) {
            head += &format!("uniform {kind} {word};");
        }
        for p in header.params.iter().filter(|p| !own.contains(p.id.as_str()) && !OFFERED.iter().any(|o| o.0 == p.id)) {
            head += &format!("uniform float {};", p.id);
        }
        head += photo_at;
        foot = format!("void main(){{vec4 c=vec4(0,0,0,1);mainImage(c,{}.xy);_o={alpha};}}", PLACE.1);
    }
    let (head, foot) = (Joined::new(&head), Joined::new(&foot));
    // Lines such as `#version` have to come first.
    let first = words.iter().rposition(Word::is_directive).map_or(0, |i| i + 1);
    let mut all = words[..first].to_vec();
    all.extend(head.words(&[]).map_err(said)?);
    let (from, to) = (all.len(), all.len() + words.len() - first);
    all.extend_from_slice(&words[first..]);
    all.extend(foot.words(&[]).map_err(said)?);
    let counted = count(&all, small).map_err(said)?;
    let part = |from: usize, to: usize| {
        let extra: Vec<_> = counted.extra.iter().filter(|e| (from..to).contains(&e.0)).map(|e| (e.0 - from, e.1.clone())).collect();
        write(&all[from..to], &extra)
    };
    // `#line` makes the numbers of the lines those of the file again.
    let text = format!(
        "{}{}\n{}{}\n#line 1\n{}\n{}",
        if whole { "" } else { "#version 300 es\n" },
        part(0, first),
        part(first, from),
        prelude(),
        part(from, to),
        part(to, all.len())
    );
    if small < 0.0 {
        verify(&text).map_err(said)?;
    }
    Ok((text, counted.most))
}

/// For our own whole shaders, which don't need the budget.
fn offset(text: &str) -> String {
    let own = format!("uniform highp vec2 _offset;\n#define _frag {}", PLACE.1);
    let text = text.replace(PLACE.0, "_frag");
    let version = text.find("#version").unwrap_or(0);
    let last = text.match_indices("#extension").last().map_or(version, |m| m.0);
    insert_after(&text, last.max(version), &own)
}

/// Puts code after the line that holds `at`. The lines behind it keep their numbers.
fn insert_after(text: &str, at: usize, code: &str) -> String {
    let end = text[at..].find('\n').map_or(text.len(), |n| at + n);
    let next = text[..end].matches('\n').count() + 2;
    format!("{}\n{code}\n#line {next}{}", &text[..end], &text[end..])
}

/// The trial only knows the translation, so an error of it shows lines from there. Shows those of the file instead.
fn in_the_file(source: &Source, error: &str) -> String {
    let (lines, place, mut line) = (source.text.lines().collect::<Vec<_>>(), format!("  {}:", source.name), None);
    let each = error.lines().map(|l| {
        if let Some(text) = line.take().filter(|_| l.starts_with("    ")) {
            return format!("    {}", clean(text));
        }
        let number = l.strip_prefix(&place).and_then(|rest| rest.split(':').next()?.parse::<usize>().ok());
        line = number.and_then(|n| lines.get(n.checked_sub(1)?)).map(|text| text.trim());
        l.to_string()
    });
    each.collect::<Vec<_>>().join("\n")
}

/// Turns the driver's `0:12(5): error: ...` into `file:12:5: ...` with the line under it. A terminal shows this, and it would obey what a
/// file can have in a comment.
fn readable(source: &Source, log: &str) -> String {
    let name = &source.name;
    let lines: Vec<&str> = source.text.lines().collect();
    let mut out = format!("{name} did not compile");
    for entry in log.lines().filter(|l| !l.trim().is_empty() && !l.contains("warning:")) {
        let entry = clean(entry);
        let place = entry.strip_prefix("0:").and_then(|s| s.split_once("): ")).and_then(|(at, message)| {
            let (line, column) = at.split_once('(')?;
            Some((line.parse::<usize>().ok()?, column.parse::<usize>().ok()?, message))
        });
        match place {
            Some((line, column, message)) => {
                let message = message.strip_prefix("error: ").unwrap_or(message);
                out += &format!("\n  {name}:{line}:{column}: {message}");
                if let Some(text) = line.checked_sub(1).and_then(|i| lines.get(i)) {
                    out += &format!("\n    {}", clean(text.trim()));
                }
            }
            None => out += &format!("\n  {entry}"),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agsl::MISTAKE;

    fn text_of(name: &str, text: &str) -> Result<Ready, String> {
        let source = Source { name: name.into(), text: text.into(), path: Some(name.into()), builtin: false };
        careful(|| ready(&source, &Header::default(), ALL))
    }

    /// Without a graphics card: what it would get.
    #[test]
    fn a_translated_shader_is_one_like_any_other() {
        let turns = "half4 main(float2 p) { while (true) {} return half4(1); }";
        let r = text_of("a.agsl", turns).unwrap();
        // The budget is in the loop of the translation, and the trial gets the translation.
        let budget = &r.full[r.full.find("while").unwrap()..];
        assert!(budget.contains("_go(") && !r.full.contains("half4"), "{}", r.full);
        assert!(!r.ours.unwrap().is_agsl());
        // The same words in a file of ours are no shader, and too many words are too many here too.
        assert!(text_of("a.frag", turns).is_err());
        let many = format!("half4 main(float2 p) {{ float x = 0; {} return half4(x); }}", "x += 1; ".repeat(45_000));
        let e = text_of("a.agsl", &many).err().unwrap();
        assert!(e.starts_with("a.agsl: ") && e.contains("written out"), "{e}");
    }

    #[test]
    fn errors_of_the_trial_show_the_file() {
        let ours = Source { name: "a:b".into(), text: "\nvec4  x;".into(), path: None, builtin: false };
        let source = Source { text: "\n  half4 x;".into(), ..ours.clone() };
        let log = "0:2(7): error: odd\n0:9(1): error: no such line\nmore";
        assert!(readable(&ours, log).contains("vec4  x;"));
        assert_eq!(in_the_file(&source, &readable(&ours, log)), readable(&source, log));
        // Errors are printed in a terminal, and it would do what stands behind an escape.
        let odd = Source { text: "\n  half4 x; // \u{1b}[2J\u{202e}é".into(), ..ours.clone() };
        for e in [readable(&odd, "0:2(7): error: odd \u{1b}[2J\nmore \u{1b}[2J"), in_the_file(&odd, &readable(&ours, log))] {
            assert!(e.contains("half4 x; // [2Jé") && !e.contains(['\u{1b}', '\u{202e}']), "{e:?}");
        }
    }

    #[test]
    fn our_own_mistake_is_an_error_of_the_file() {
        assert!(text_of("a.agsl", MISTAKE).err().unwrap().contains("made a mistake with this file"));
        assert_eq!(careful(|| Ok(1)), Ok(1));
    }
}
