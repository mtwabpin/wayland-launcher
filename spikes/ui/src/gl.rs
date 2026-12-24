//! Our own GLSL ES 3.00 renderer: EGL without a window, an offscreen framebuffer, and two ways to hand
//! the picture to GPUI. Knows nothing about GPUI.
//!
//! - `Readback`: the pixels come back to the CPU through two pixel buffers, one frame late, so the
//!   GPU is never waited for unless it is a whole frame behind.
//! - `Dmabuf`: it draws into buffers that can be opened by another graphics API. No pixel touches the CPU.
//!   The buffers come from GBM: a texture made by GL itself is exported by Mesa without a layout
//!   ("modifier" is invalid on this GPU), and Vulkan can't import that.

use anyhow::{Context as _, Result, anyhow, bail};
use glow::HasContext as _;
use khronos_egl as egl;
use std::{
    ffi::c_void,
    os::fd::{AsRawFd as _, FromRawFd as _, IntoRawFd as _, OwnedFd},
    time::{Duration, Instant},
};

const PLATFORM_SURFACELESS_MESA: egl::Enum = 0x31DD;
const VERTEX: &str = "#version 300 es\nin vec2 a;void main(){gl_Position=vec4(a,0.,1.);}";

/// The theme, in the names the shaders use. Same values as gruvbox in the mockup.
const THEME: [(&str, u32); 10] = [
    ("bg", 0x1d2021),
    ("surface", 0x3c3836),
    ("fg", 0xfbf1c7),
    ("dim", 0xbdae93),
    ("accent", 0x8ec07c),
    ("good", 0xb8bb26),
    ("warn", 0xfabd2f),
    ("error", 0xfb4934),
    ("info", 0x83a598),
    ("link", 0x83a598),
];

type CreateImage = unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut c_void, *const i32) -> *mut c_void;
type QueryModifiers = unsafe extern "system" fn(*mut c_void, i32, i32, *mut u64, *mut u32, *mut i32) -> u32;
type ImageTarget = unsafe extern "system" fn(u32, *mut c_void);
type GbmDevice = unsafe extern "C" fn(i32) -> *mut c_void;
type GbmCreate = unsafe extern "C" fn(*mut c_void, u32, u32, u32, *const u64, u32) -> *mut c_void;
type GbmInt = unsafe extern "C" fn(*mut c_void) -> i32;
type GbmModifier = unsafe extern "C" fn(*mut c_void) -> u64;

const EGL_LINUX_DMA_BUF_EXT: u32 = 0x3270;
/// DRM_FORMAT_ABGR8888: red first in memory, like GL's RGBA8.
const FOURCC: u32 = 0x3432_4241;

/// One plane of an exported texture.
pub struct Exported {
    pub fd: OwnedFd,
    pub modifier: u64,
    pub stride: i32,
    pub offset: i32,
}

/// Where the time of one frame went, on the CPU.
#[derive(Clone, Copy, Default, Debug)]
pub struct FrameCost {
    /// Issue the draw call and start the transfer.
    pub draw: Duration,
    /// Wait for the GPU, only when it is a whole frame behind.
    pub wait: Duration,
    /// Copy the pixels out of the mapped buffer, bottom row first.
    pub copy: Duration,
}

pub struct Renderer {
    egl: egl::DynamicInstance<egl::EGL1_5>,
    display: egl::Display,
    context: egl::Context,
    gl: glow::Context,
    program: glow::Program,
    uniforms: Vec<(String, u32, glow::UniformLocation)>,
    params: Vec<(String, f32)>,
    width: i32,
    height: i32,
    targets: [(glow::Texture, glow::Framebuffer); 2],
    pixels: [glow::Buffer; 2],
    fences: [Option<glow::Fence>; 2],
    frame: usize,
    pub compile: Duration,
}

impl Renderer {
    pub fn new(source: &str, width: i32, height: i32) -> Result<Self> {
        let start = Instant::now();
        // SAFETY: libEGL is the system's, loaded once and kept for the life of the process.
        let egl = unsafe { egl::DynamicInstance::<egl::EGL1_5>::load_required() }.map_err(|e| anyhow!("libEGL: {e:?}"))?;
        // SAFETY: the surfaceless platform takes no native display.
        let display = unsafe { egl.get_platform_display(PLATFORM_SURFACELESS_MESA, std::ptr::null_mut(), &[egl::ATTRIB_NONE]) }?;
        egl.initialize(display)?;
        egl.bind_api(egl::OPENGL_ES_API)?;
        // SAFETY: a null config is what EGL_KHR_no_config_context asks for; Mesa has it.
        let no_config = unsafe { egl::Config::from_ptr(std::ptr::null_mut()) };
        let context = egl.create_context(display, no_config, None, &[egl::CONTEXT_MAJOR_VERSION, 3, egl::NONE])?;
        egl.make_current(display, None, None, Some(context))?;
        // SAFETY: the context is current on this thread, here and in every call below through `current`.
        unsafe {
            let gl =
                glow::Context::from_loader_function(|name| egl.get_proc_address(name).map_or(std::ptr::null(), |f| f as *const c_void));
            let program = link(&gl, source)?;
            let mut uniforms = Vec::new();
            for i in 0..gl.get_active_uniforms(program) {
                if let Some(u) = gl.get_active_uniform(program, i)
                    && let Some(location) = gl.get_uniform_location(program, &u.name)
                {
                    uniforms.push((u.name, u.utype, location));
                }
            }
            let quad = gl.create_buffer().map_err(|e| anyhow!(e))?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(quad));
            let corners: [f32; 6] = [-1., -1., 3., -1., -1., 3.];
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, std::slice::from_raw_parts(corners.as_ptr().cast(), 24), glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 0, 0);
            // Photos and the text behind a shader are one empty pixel here.
            let blank = gl.create_texture().map_err(|e| anyhow!(e))?;
            gl.bind_texture(glow::TEXTURE_2D, Some(blank));
            gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, 1, 1);

            let mut targets = Vec::new();
            let mut pixels = Vec::new();
            for _ in 0..2 {
                let texture = gl.create_texture().map_err(|e| anyhow!(e))?;
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, width, height);
                gl.active_texture(glow::TEXTURE0);
                let framebuffer = gl.create_framebuffer().map_err(|e| anyhow!(e))?;
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
                gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
                if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                    bail!("framebuffer is not complete");
                }
                targets.push((texture, framebuffer));
                let buffer = gl.create_buffer().map_err(|e| anyhow!(e))?;
                gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(buffer));
                gl.buffer_data_size(glow::PIXEL_PACK_BUFFER, width * height * 4, glow::STREAM_READ);
                pixels.push(buffer);
            }
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
            Ok(Self {
                display,
                context,
                gl,
                program,
                uniforms,
                params: params(source),
                width,
                height,
                targets: [targets[0], targets[1]],
                pixels: [pixels[0], pixels[1]],
                fences: [None, None],
                frame: 0,
                compile: start.elapsed(),
                egl,
            })
        }
    }

    pub fn describe(&self) -> String {
        // SAFETY: the context is current, see `new`.
        unsafe { format!("{} on {}", self.gl.get_parameter_string(glow::VERSION), self.gl.get_parameter_string(glow::RENDERER)) }
    }

    /// Another GL user on this thread may have made its own context current.
    fn current(&self) -> Result<()> {
        if self.egl.get_current_context() != Some(self.context) {
            self.egl.make_current(self.display, None, None, Some(self.context))?;
        }
        Ok(())
    }

    fn draw(&mut self, target: usize, time: f32) {
        let gl = &self.gl;
        let (w, h) = (self.width as f32, self.height as f32);
        // SAFETY: the context is current, see `new`; locations belong to `program`.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.targets[target].1));
            gl.viewport(0, 0, self.width, self.height);
            gl.use_program(Some(self.program));
            for (name, kind, at) in &self.uniforms {
                let at = Some(at);
                if let Some((_, hex)) = THEME.iter().find(|(n, _)| n == name) {
                    let c = |shift: u32| ((hex >> shift) & 255) as f32 / 255.;
                    gl.uniform_4_f32(at, c(16), c(8), c(0), 1.);
                    continue;
                }
                match name.as_str() {
                    "resolution" => gl.uniform_2_f32(at, w, h),
                    "photoSize" => gl.uniform_2_f32(at, 1., 1.),
                    "cell" => gl.uniform_2_f32(at, h / 60., h / 30.),
                    "date" => gl.uniform_4_f32(at, 2026., 12., 24., 17. * 3600.),
                    "sk_height" => gl.uniform_1_f32(at, h),
                    "time" => gl.uniform_1_f32(at, time),
                    "dark" | "wallpaper" => gl.uniform_1_f32(at, 1.),
                    "touchAge" => gl.uniform_1_f32(at, 99.),
                    _ => {
                        if let Some((_, v)) = self.params.iter().find(|(n, _)| n == name) {
                            if *kind == glow::INT { gl.uniform_1_i32(at, *v as i32) } else { gl.uniform_1_f32(at, *v) }
                        }
                    }
                }
            }
            gl.clear_color(0., 0., 0., 0.);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
    }

    /// Draws a frame and copies the one before it into `out` as BGRA, top row first.
    /// Returns nothing on the very first call.
    pub fn readback(&mut self, time: f32, out: &mut Vec<u8>) -> Result<Option<FrameCost>> {
        self.current()?;
        let (now, before) = (self.frame % 2, (self.frame + 1) % 2);
        let mut cost = FrameCost::default();
        let start = Instant::now();
        self.draw(now, time);
        let gl = &self.gl;
        // SAFETY: the context is current; the mapped range is as long as the buffer made in `new`.
        unsafe {
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(self.pixels[now]));
            gl.read_pixels(0, 0, self.width, self.height, glow::BGRA, glow::UNSIGNED_BYTE, glow::PixelPackData::BufferOffset(0));
            self.fences[now] = Some(gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0).map_err(|e| anyhow!(e))?);
            gl.flush();
            cost.draw = start.elapsed();
            self.frame += 1;
            let Some(fence) = self.fences[before].take() else {
                gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
                return Ok(None);
            };
            let start = Instant::now();
            gl.client_wait_sync(fence, 0, 100_000_000);
            gl.delete_sync(fence);
            cost.wait = start.elapsed();
            let start = Instant::now();
            let (row, rows) = (self.width as usize * 4, self.height as usize);
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(self.pixels[before]));
            let mapped = gl.map_buffer_range(glow::PIXEL_PACK_BUFFER, 0, (row * rows) as i32, glow::MAP_READ_BIT);
            if mapped.is_null() {
                bail!("mapping the pixel buffer failed: {:#x}", gl.get_error());
            }
            let mapped = std::slice::from_raw_parts(mapped, row * rows);
            out.clear();
            out.reserve(row * rows);
            for line in mapped.chunks_exact(row).rev() {
                out.extend_from_slice(line);
            }
            gl.unmap_buffer(glow::PIXEL_PACK_BUFFER);
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
            cost.copy = start.elapsed();
        }
        Ok(Some(cost))
    }

    /// Moves both targets into buffers that another API can open, and returns those.
    pub fn export(&mut self) -> Result<[Exported; 2]> {
        self.current()?;
        let node = std::fs::read_dir("/dev/dri")?
            .filter_map(|entry| Some(entry.ok()?.path()))
            .find(|path| path.to_string_lossy().contains("renderD"))
            .context("no render node")?;
        // Both the file and the library stay open for as long as the process lives, because the buffers need them.
        let node = std::fs::File::options().read(true).write(true).open(node)?.into_raw_fd();
        // SAFETY: the signatures are those of gbm.h and of the EGL and GL extensions named here.
        unsafe {
            let find = |name: &str| self.egl.get_proc_address(name).with_context(|| format!("{name} is missing"));
            let create = std::mem::transmute::<extern "system" fn(), CreateImage>(find("eglCreateImageKHR")?);
            let query = std::mem::transmute::<extern "system" fn(), QueryModifiers>(find("eglQueryDmaBufModifiersEXT")?);
            let bind = std::mem::transmute::<extern "system" fn(), ImageTarget>(find("glEGLImageTargetTexture2DOES")?);
            let gbm: &'static libloading::Library = Box::leak(Box::new(libloading::Library::new("libgbm.so.1")?));
            let int = |name: &str| gbm.get::<GbmInt>(name.as_bytes());

            // Layouts GL can draw to. AMD's compressed ones need more than one plane, which wgpu can't import.
            let (mut modifiers, mut external, mut count) = ([0u64; 64], [0u32; 64], 0);
            query(self.display.as_ptr(), FOURCC as i32, 64, modifiers.as_mut_ptr(), external.as_mut_ptr(), &mut count);
            let compressed = |m: u64| m >> 56 == 2 && (m >> 13) & 1 == 1;
            let usable: Vec<u64> =
                (0..count as usize).filter(|&i| external[i] == 0 && !compressed(modifiers[i])).map(|i| modifiers[i]).collect();

            let device = gbm.get::<GbmDevice>(b"gbm_create_device")?(node);
            let mut one = |target: usize| -> Result<Exported> {
                let buffer = gbm.get::<GbmCreate>(b"gbm_bo_create_with_modifiers")?(
                    device,
                    self.width as u32,
                    self.height as u32,
                    FOURCC,
                    usable.as_ptr(),
                    usable.len() as u32,
                );
                if buffer.is_null() {
                    bail!("GBM made no buffer for {} layouts", usable.len());
                }
                let fd = OwnedFd::from_raw_fd(int("gbm_bo_get_fd")?(buffer));
                let stride = int("gbm_bo_get_stride")?(buffer);
                let modifier = gbm.get::<GbmModifier>(b"gbm_bo_get_modifier")?(buffer);
                #[rustfmt::skip]
                let attributes = [
                    egl::WIDTH, self.width, egl::HEIGHT, self.height,
                    0x3271, FOURCC as i32,                                          // EGL_LINUX_DRM_FOURCC_EXT
                    0x3272, fd.as_raw_fd(), 0x3273, 0, 0x3274, stride,              // plane 0: fd, offset, pitch
                    0x3443, modifier as u32 as i32, 0x3444, (modifier >> 32) as i32, // plane 0: layout, low and high
                    egl::NONE,
                ];
                let image =
                    create(self.display.as_ptr(), std::ptr::null_mut(), EGL_LINUX_DMA_BUF_EXT, std::ptr::null_mut(), attributes.as_ptr());
                if image.is_null() {
                    bail!("eglCreateImageKHR failed: {:?}", self.egl.get_error());
                }
                let gl = &self.gl;
                let texture = gl.create_texture().map_err(|e| anyhow!(e))?;
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                bind(glow::TEXTURE_2D, image);
                gl.active_texture(glow::TEXTURE0);
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.targets[target].1));
                gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
                if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                    bail!("GL can't draw into the shared buffer (layout {modifier:#x})");
                }
                self.targets[target].0 = texture;
                Ok(Exported { fd, modifier, stride, offset: 0 })
            };
            Ok([one(0)?, one(1)?])
        }
    }

    /// Draws a frame and returns the index of the texture that is finished: the one before it.
    pub fn draw_shared(&mut self, time: f32) -> Result<Option<(usize, FrameCost)>> {
        self.current()?;
        let (now, before) = (self.frame % 2, (self.frame + 1) % 2);
        let mut cost = FrameCost::default();
        let start = Instant::now();
        self.draw(now, time);
        // SAFETY: the context is current.
        unsafe {
            self.fences[now] = Some(self.gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0).map_err(|e| anyhow!(e))?);
            self.gl.flush();
            cost.draw = start.elapsed();
            self.frame += 1;
            let Some(fence) = self.fences[before].take() else { return Ok(None) };
            let start = Instant::now();
            self.gl.client_wait_sync(fence, 0, 100_000_000);
            self.gl.delete_sync(fence);
            cost.wait = start.elapsed();
        }
        Ok(Some((before, cost)))
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // The context owns every GL object made here.
        let _ = self.egl.make_current(self.display, None, None, None);
        let _ = self.egl.destroy_context(self.display, self.context);
    }
}

/// # Safety
/// A GLES 3 context must be current.
unsafe fn link(gl: &glow::Context, source: &str) -> Result<glow::Program> {
    // SAFETY: the caller made a context current.
    unsafe {
        let program = gl.create_program().map_err(|e| anyhow!(e))?;
        for (kind, text) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, source)] {
            let shader = gl.create_shader(kind).map_err(|e| anyhow!(e))?;
            gl.shader_source(shader, text);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                bail!("shader: {}", gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
        }
        gl.bind_attrib_location(program, 0, "a");
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            bail!("link: {}", gl.get_program_info_log(program));
        }
        Ok(program)
    }
}

/// Defaults from `// @param name min..max = value`. `fade` stays 0, as in the mockup.
fn params(source: &str) -> Vec<(String, f32)> {
    source
        .lines()
        .filter_map(|line| {
            let mut words = line.strip_prefix("// @param ")?.split_whitespace();
            let name = words.next().filter(|name| *name != "fade")?;
            let value = words.skip_while(|word| *word != "=").nth(1)?;
            Some((name.to_owned(), value.parse().ok()?))
        })
        .collect()
}
