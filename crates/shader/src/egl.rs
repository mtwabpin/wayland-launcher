//! An EGL display and an OpenGL ES 3 context, with a window system or without one.
use khronos_egl as egl;
use std::ffi::c_void;
use std::os::fd::{FromRawFd, OwnedFd};

// Numbers of extensions, which the crate `khronos-egl` doesn't have. They are in the header `EGL/eglext.h`, under the name behind each.
const PLATFORM_WAYLAND: egl::Enum = 0x31D8; // EGL_PLATFORM_WAYLAND_EXT
const PLATFORM_SURFACELESS: egl::Enum = 0x31DD; // EGL_PLATFORM_SURFACELESS_MESA
const CONTEXT_PRIORITY_LEVEL: egl::Int = 0x3100; // EGL_CONTEXT_PRIORITY_LEVEL_IMG
const CONTEXT_PRIORITY_LOW: egl::Int = 0x3103; // EGL_CONTEXT_PRIORITY_LOW_IMG
const NATIVE_FENCE: egl::Enum = 0x3144; // EGL_SYNC_NATIVE_FENCE_ANDROID
// The first extension for contexts that notice a reset. Later EGL itself got the same, with other numbers for these two.
const ROBUST_ACCESS_EXT: egl::Int = 0x30BF; // EGL_CONTEXT_OPENGL_ROBUST_ACCESS_EXT
const RESET_STRATEGY_EXT: egl::Int = 0x3138; // EGL_CONTEXT_OPENGL_RESET_NOTIFICATION_STRATEGY_EXT

pub type Api = egl::DynamicInstance<egl::EGL1_5>;
type DupFence = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
type ResetStatus = unsafe extern "system" fn() -> u32;

pub struct Egl {
    pub api: Api,
    pub display: egl::Display,
    pub config: egl::Config,
    pub context: egl::Context,
    pub low_priority: bool,
    attributes: Vec<egl::Int>,
    dup_fence: Option<DupFence>,
    reset_status: Option<ResetStatus>,
}

pub enum Target {
    /// A pointer to a live `wl_display`.
    Wayland(*mut c_void),
    /// No window system at all: images and previews.
    Surfaceless,
}

fn why(what: &str) -> impl Fn(egl::Error) -> String + '_ {
    move |e| format!("{what} failed: {e}")
}

impl Egl {
    /// The context gives way to other programs' work on the graphics card, and learns about a reset instead of taking the process down.
    pub fn new(target: Target) -> Result<Egl, String> {
        // SAFETY: libEGL is the system's own and stays loaded.
        let api = unsafe { Api::load_required() }.map_err(|e| format!("Can't load libEGL.so.1, so nothing can be drawn: {e:?}"))?;
        let (platform, native, surface) = match target {
            Target::Wayland(d) => (PLATFORM_WAYLAND, d, egl::WINDOW_BIT),
            Target::Surfaceless => (PLATFORM_SURFACELESS, egl::DEFAULT_DISPLAY, 0),
        };
        // SAFETY: the caller hands over a live display, or none.
        let display = unsafe { api.get_platform_display(platform, native, &[egl::ATTRIB_NONE]) }.map_err(why("eglGetPlatformDisplay"))?;
        api.initialize(display).map_err(why("eglInitialize"))?;
        api.bind_api(egl::OPENGL_ES_API).map_err(why("eglBindAPI"))?;
        // No alpha in the window: the compositor can then skip blending and whatever lies under the wallpaper.
        #[rustfmt::skip]
        let want = [egl::SURFACE_TYPE, surface, egl::RENDERABLE_TYPE, egl::OPENGL_ES3_BIT, egl::RED_SIZE, 8, egl::GREEN_SIZE, 8, egl::BLUE_SIZE, 8, egl::ALPHA_SIZE, 0, egl::NONE];
        let mut configs = Vec::with_capacity(64);
        api.choose_config(display, &want, &mut configs).map_err(why("eglChooseConfig"))?;
        // eglChooseConfig sorts deeper colours first (10 bits per channel), so ask for exactly 8 and no alpha.
        let bits = |c, what| api.get_config_attrib(display, c, what).unwrap_or(-1);
        let config = configs.iter().copied().find(|&c| bits(c, egl::RED_SIZE) == 8 && bits(c, egl::ALPHA_SIZE) == 0);
        let config = config.ok_or("No EGL config with 8 bits per colour and no alpha")?;
        let extensions = api.query_string(Some(display), egl::EXTENSIONS).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let has = |name| extensions.split(' ').any(|e| e == name);
        let low_priority = has("EGL_IMG_context_priority");
        let mut attributes = vec![egl::CONTEXT_MAJOR_VERSION, 3, egl::CONTEXT_MINOR_VERSION, 0];
        if has("EGL_EXT_create_context_robustness") {
            attributes.extend([ROBUST_ACCESS_EXT, 1, RESET_STRATEGY_EXT, egl::LOSE_CONTEXT_ON_RESET]);
        } else if has("EGL_KHR_create_context") {
            let (robust, strategy) = (egl::CONTEXT_OPENGL_ROBUST_ACCESS, egl::CONTEXT_OPENGL_RESET_NOTIFICATION_STRATEGY);
            attributes.extend([robust, 1, strategy, egl::LOSE_CONTEXT_ON_RESET]);
        }
        if low_priority {
            attributes.extend([CONTEXT_PRIORITY_LEVEL, CONTEXT_PRIORITY_LOW]);
        }
        attributes.push(egl::NONE);
        let context = api.create_context(display, config, None, &attributes).map_err(why("eglCreateContext"))?;
        api.make_current(display, None, None, Some(context)).map_err(why("eglMakeCurrent without a surface"))?;
        let dup_fence = has("EGL_ANDROID_native_fence_sync").then(|| api.get_proc_address("eglDupNativeFenceFDANDROID")).flatten();
        // SAFETY: the signature is the extension's.
        let dup_fence = dup_fence.map(|f| unsafe { std::mem::transmute::<extern "system" fn(), DupFence>(f) });
        let reset_status = ["glGetGraphicsResetStatusKHR", "glGetGraphicsResetStatusEXT", "glGetGraphicsResetStatus"]
            .iter()
            .find_map(|n| api.get_proc_address(n));
        // SAFETY: as above.
        let reset_status = reset_status.map(|f| unsafe { std::mem::transmute::<extern "system" fn(), ResetStatus>(f) });
        Ok(Egl { api, display, config, context, low_priority, attributes, dup_fence, reset_status })
    }

    /// A second context that shares programs and textures, for another thread.
    pub fn shared_context(&self) -> Result<egl::Context, String> {
        self.api.create_context(self.display, self.config, Some(self.context), &self.attributes).map_err(why("a second eglCreateContext"))
    }

    /// OpenGL functions of the context. It must be current, as it is after `new`.
    pub fn gl(&self) -> glow::Context {
        load_gl(&self.api)
    }

    /// The graphics card was reset, because of us or of another program. Nothing made with this context works any more.
    pub fn lost(&self) -> bool {
        // SAFETY: the context is current.
        self.reset_status.is_some_and(|status| unsafe { status() } != 0)
    }

    /// Something to wait for with `poll`: readable once the graphics card has finished everything up to here. None where the driver can't.
    pub fn fence(&self, gl: &glow::Context) -> Option<OwnedFd> {
        let dup = self.dup_fence?;
        // SAFETY: the context is current, and the sync object lives until it is destroyed below.
        unsafe {
            let sync = self.api.create_sync(self.display, NATIVE_FENCE, &[egl::ATTRIB_NONE]).ok()?;
            glow::HasContext::flush(gl); // The file only exists once the work is on its way.
            let fd = dup(self.display.as_ptr(), sync.as_ptr());
            let _ = self.api.destroy_sync(self.display, sync);
            (fd >= 0).then(|| OwnedFd::from_raw_fd(fd))
        }
    }
}

pub fn load_gl(api: &Api) -> glow::Context {
    // SAFETY: EGL returns functions that fit their names.
    unsafe { glow::Context::from_loader_function(|name| api.get_proc_address(name).map_or(std::ptr::null(), |f| f as *const c_void)) }
}

impl Drop for Egl {
    fn drop(&mut self) {
        let _ = self.api.make_current(self.display, None, None, None);
        // The display stays: EGL hands out the same one to everybody in this process.
        let _ = self.api.destroy_context(self.display, self.context);
    }
}
