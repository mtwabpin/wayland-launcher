//! Compiles shaders and draws them into whatever framebuffer is bound, or into an `Offscreen` picture.

use super::host::{COLOR_NAMES, Frame, sample_value};
use super::Header;
use glow::HasContext;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const TIME_ELAPSED: u32 = 0x88BF;
const GPU_DISJOINT: u32 = 0x8FBB;

/// A compiled shader. Dropping it does not free the program: hand it back with `Renderer::delete`.
pub struct Shader {
    pub name: String,
    pub header: Header,
    /// False when every frame would look the same, so one is enough.
    pub animated: bool,
    /// The picture depends on the date or the hour, so a still one goes stale slowly.
    pub uses_date: bool,
    pub compile_time: Duration,
    program: glow::Program,
    uniforms: HashMap<String, (glow::UniformLocation, u32)>,
}

/// Rows `y..y + rows` counted from the bottom, as OpenGL does. Big pictures are drawn strip by strip.
#[derive(Clone, Copy)]
pub struct Strip {
    pub y: u32,
    pub rows: u32,
}

pub struct Renderer {
    pub gl: glow::Context,
    vertex: glow::Shader,
    has_timer: bool,
    idle_queries: Vec<glow::Query>,
    pending_queries: VecDeque<glow::Query>,
}

impl Renderer {
    pub fn new(gl: glow::Context) -> Result<Renderer, String> {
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
            // `content` and `photo`: one transparent pixel, because nothing lies under a wallpaper.
            let empty = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(empty));
            gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, 1, 1, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(&[0; 4])));
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
            gl.disable(glow::DITHER);
            let has_timer = gl.supported_extensions().contains("GL_EXT_disjoint_timer_query");
            Ok(Renderer { gl, vertex, has_timer, idle_queries: vec![], pending_queries: VecDeque::new() })
        }
    }

    pub fn driver(&self) -> String {
        unsafe { format!("{}, {}", self.gl.get_parameter_string(glow::RENDERER), self.gl.get_parameter_string(glow::VERSION)) }
    }

    pub fn has_gpu_timer(&self) -> bool {
        self.has_timer
    }

    pub fn max_size(&self) -> u32 {
        // MAX_VIEWPORT_DIMS is two numbers: asking for it with `get_parameter_i32` overwrites the stack.
        let mut viewport = [0; 2];
        unsafe {
            self.gl.get_parameter_i32_slice(glow::MAX_VIEWPORT_DIMS, &mut viewport);
            self.gl.get_parameter_i32(glow::MAX_RENDERBUFFER_SIZE).min(viewport[0]).min(viewport[1]) as u32
        }
    }

    /// The error names the file, line and column, and shows the line.
    pub fn compile(&self, name: &str, source: &str) -> Result<Shader, String> {
        let start = Instant::now();
        let header = Header::parse(source);
        // Shaders in the gallery are complete. Ones people write only have `mainImage`, so they get the rest.
        let complete = source.trim_start().starts_with("#version");
        let full = if complete { source.to_string() } else { wrap(source, &header) };
        let gl = &self.gl;
        unsafe {
            let fragment = gl.create_shader(glow::FRAGMENT_SHADER)?;
            gl.shader_source(fragment, &full);
            gl.compile_shader(fragment);
            if !gl.get_shader_compile_status(fragment) {
                let log = gl.get_shader_info_log(fragment);
                gl.delete_shader(fragment);
                return Err(readable(name, source, &log));
            }
            let program = gl.create_program()?;
            gl.attach_shader(program, self.vertex);
            gl.attach_shader(program, fragment);
            gl.bind_attrib_location(program, 0, "a");
            gl.link_program(program);
            gl.delete_shader(fragment);
            if !gl.get_program_link_status(program) {
                let log = gl.get_program_info_log(program);
                gl.delete_program(program);
                return Err(readable(name, source, &log));
            }
            let mut uniforms = HashMap::new();
            for i in 0..gl.get_program_parameter_i32(program, glow::ACTIVE_UNIFORMS) as u32 {
                if let Some(u) = gl.get_active_uniform(program, i)
                    && let Some(location) = gl.get_uniform_location(program, &u.name)
                {
                    uniforms.insert(u.name, (location, u.utype));
                }
            }
            // The driver drops uniforms that don't change the picture, so this can't be fooled by a comment.
            let animated = (header.animated || !complete) && uniforms.contains_key("time");
            let uses_date = uniforms.contains_key("date");
            Ok(Shader { name: name.into(), header, animated, uses_date, compile_time: start.elapsed(), program, uniforms })
        }
    }

    pub fn delete(&self, shader: Shader) {
        unsafe { self.gl.delete_program(shader.program) }
    }

    /// Draws over the theme's background color. With `transparent` the picture keeps its own alpha instead.
    pub fn draw(&mut self, shader: &Shader, frame: &Frame, strip: Option<Strip>, transparent: bool) {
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
            gl.viewport(0, 0, frame.width as i32, frame.height as i32);
            set("sk_height", &[h]);
            set("resolution", &[w, h]);
            set("photoSize", &[1.0, 1.0]);
            set("cell", &[h / 60.0, h / 30.0]);
            set("time", &[frame.time as f32]);
            set("dark", &[if frame.theme.light { 0.0 } else { 1.0 }]);
            set("wallpaper", &[1.0]);
            set("touchAge", &[99.0]);
            set("date", &frame.date);
            for (i, name) in COLOR_NAMES.iter().enumerate() {
                set(name, &frame.theme.color(i));
            }
            set("link", &frame.theme.color(8));
            for p in &shader.header.params {
                let chosen = frame.params.iter().find(|(id, _)| *id == p.id).map(|(_, v)| v.clamp(p.min, p.max));
                set(&p.id, &[chosen.or_else(|| sample_value(&shader.name, &p.id)).unwrap_or(p.default)]);
            }
            match strip {
                Some(s) => {
                    gl.enable(glow::SCISSOR_TEST);
                    gl.scissor(0, s.y as i32, frame.width as i32, s.rows as i32);
                }
                None => gl.disable(glow::SCISSOR_TEST),
            }
            if transparent {
                gl.disable(glow::BLEND);
            } else {
                // Shaders return premultiplied color.
                let [r, g, b, a] = frame.theme.bg();
                gl.clear_color(r, g, b, a);
                gl.clear(glow::COLOR_BUFFER_BIT);
                gl.enable(glow::BLEND);
                gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            }
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
    }

    /// Runs `work` between two GPU timestamps. Collect the results later with `gpu_times`.
    pub fn timed<T>(&mut self, work: impl FnOnce(&mut Self) -> T) -> T {
        if !self.has_timer {
            return work(self);
        }
        let query = self.idle_queries.pop().or_else(|| unsafe { self.gl.create_query().ok() });
        if let Some(q) = query {
            unsafe { self.gl.begin_query(TIME_ELAPSED, q) };
        }
        let out = work(self);
        if let Some(q) = query {
            unsafe { self.gl.end_query(TIME_ELAPSED) };
            self.pending_queries.push_back(q);
        }
        out
    }

    /// GPU time of finished `timed` calls, oldest first, `None` where the driver says the clock was disturbed.
    /// With `wait` it blocks until all are finished.
    pub fn gpu_times(&mut self, wait: bool) -> Vec<Option<Duration>> {
        let mut out = vec![];
        while let Some(&q) = self.pending_queries.front() {
            unsafe {
                if !wait && self.gl.get_query_parameter_u32(q, glow::QUERY_RESULT_AVAILABLE) == 0 {
                    break;
                }
                let ns = self.gl.get_query_parameter_u64(q, glow::QUERY_RESULT);
                out.push((self.gl.get_parameter_i32(GPU_DISJOINT) == 0).then_some(Duration::from_nanos(ns)));
            }
            self.idle_queries.push(self.pending_queries.pop_front().unwrap());
        }
        out
    }
}

/// A picture without a window.
pub struct Offscreen {
    pub width: u32,
    pub height: u32,
    framebuffer: glow::Framebuffer,
    buffer: glow::Renderbuffer,
}

impl Offscreen {
    /// Creates the picture and binds it, so the next `draw` goes there.
    pub fn new(r: &Renderer, width: u32, height: u32) -> Result<Offscreen, String> {
        let max = r.max_size();
        if width == 0 || height == 0 || width > max || height > max {
            return Err(format!("{width}x{height} is outside what this GPU can draw (1 to {max} on each side)"));
        }
        unsafe {
            let gl = &r.gl;
            let (framebuffer, buffer) = (gl.create_framebuffer()?, gl.create_renderbuffer()?);
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(buffer));
            gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, width as i32, height as i32);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(buffer));
            match gl.check_framebuffer_status(glow::FRAMEBUFFER) {
                glow::FRAMEBUFFER_COMPLETE => Ok(Offscreen { width, height, framebuffer, buffer }),
                s => Err(format!("the GPU can't make a {width}x{height} picture (status {s:#x})")),
            }
        }
    }

    /// Pixels as RGBA, top row first.
    pub fn read(&self, r: &Renderer) -> Vec<u8> {
        let stride = self.width as usize * 4;
        let mut pixels = vec![0; stride * self.height as usize];
        unsafe {
            r.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            r.gl.read_pixels(0, 0, self.width as i32, self.height as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut pixels)));
        }
        // OpenGL's first row is the bottom one.
        let (top, bottom) = pixels.split_at_mut(stride * (self.height as usize / 2));
        for (a, b) in top.chunks_exact_mut(stride).zip(bottom.chunks_exact_mut(stride).rev()) {
            a.swap_with_slice(b);
        }
        pixels
    }

    pub fn delete(self, r: &Renderer) {
        unsafe {
            r.gl.delete_framebuffer(self.framebuffer);
            r.gl.delete_renderbuffer(self.buffer);
        }
    }
}

/// Adds what a shader with only `mainImage` leaves out. `#line` keeps line numbers those of the file.
fn wrap(source: &str, header: &Header) -> String {
    let params: String = header.params.iter().map(|p| format!("uniform float {};\n", p.id)).collect();
    format!(
        "#version 300 es\nprecision highp float;\nprecision highp int;\nout vec4 _o;\nuniform vec2 resolution;\nuniform float time,dark;\n\
         uniform vec4 date,bg,surface,fg,dim,accent,good,warn,error,info;\n{params}#line 1\n{source}\n\
         void main(){{vec4 c=vec4(0,0,0,1);mainImage(c,gl_FragCoord.xy);_o=c;}}"
    )
}

/// Turns the driver's `0:12(5): error: ...` into `file:12:5: ...` with the line under it.
fn readable(name: &str, source: &str, log: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let mut out = format!("{name} did not compile");
    for entry in log.lines().filter(|l| !l.trim().is_empty() && !l.contains("warning:")) {
        let place = entry.strip_prefix("0:").and_then(|s| s.split_once("): ")).and_then(|(at, message)| {
            let (line, column) = at.split_once('(')?;
            Some((line.parse::<usize>().ok()?, column.parse::<usize>().ok()?, message))
        });
        match place {
            Some((line, column, message)) => {
                let message = message.strip_prefix("error: ").unwrap_or(message);
                out += &format!("\n  {name}:{line}:{column}: {message}");
                if let Some(text) = line.checked_sub(1).and_then(|i| lines.get(i)) {
                    out += &format!("\n    {}", text.trim());
                }
            }
            None => out += &format!("\n  {entry}"),
        }
    }
    out
}
