//! An EGL display and an OpenGL ES 3 context, with a window system or without one.

use khronos_egl as egl;
use std::ffi::c_void;

const PLATFORM_WAYLAND: egl::Enum = 0x31D8;
const PLATFORM_SURFACELESS: egl::Enum = 0x31DD;
const CONTEXT_PRIORITY_LEVEL: egl::Int = 0x3100;
const CONTEXT_PRIORITY_LOW: egl::Int = 0x3103;

pub type Api = egl::Instance<egl::Static>;

pub struct Egl {
    pub api: Api,
    pub display: egl::Display,
    pub config: egl::Config,
    pub context: egl::Context,
    pub low_priority: bool,
}

pub enum Target {
    /// A pointer to a live `wl_display`.
    Wayland(*mut c_void),
    /// No window system at all: image export and measurements.
    Surfaceless,
}

fn why(what: &str) -> impl Fn(egl::Error) -> String + '_ {
    move |e| format!("{what} failed: {e}")
}

impl Egl {
    /// `low_priority` asks the driver to let other programs' GPU work go first.
    pub fn new(target: Target, low_priority: bool) -> Result<Egl, String> {
        let api = egl::Instance::new(egl::Static);
        let (platform, native, surface) = match target {
            Target::Wayland(d) => (PLATFORM_WAYLAND, d, egl::WINDOW_BIT),
            Target::Surfaceless => (PLATFORM_SURFACELESS, egl::DEFAULT_DISPLAY, 0),
        };
        let display = unsafe { api.get_platform_display(platform, native, &[egl::ATTRIB_NONE]) }.map_err(why("eglGetPlatformDisplay"))?;
        api.initialize(display).map_err(why("eglInitialize"))?;
        api.bind_api(egl::OPENGL_ES_API).map_err(why("eglBindAPI"))?;
        // No alpha in the window: the compositor can then skip blending and whatever lies under the wallpaper.
        let want = [egl::SURFACE_TYPE, surface, egl::RENDERABLE_TYPE, egl::OPENGL_ES3_BIT, egl::RED_SIZE, 8, egl::GREEN_SIZE, 8, egl::BLUE_SIZE, 8, egl::ALPHA_SIZE, 0, egl::NONE];
        let mut configs = Vec::with_capacity(64);
        api.choose_config(display, &want, &mut configs).map_err(why("eglChooseConfig"))?;
        // eglChooseConfig sorts deeper colors first (10 bits per channel), so ask for exactly 8 and no alpha.
        let bits = |c, what| api.get_config_attrib(display, c, what).unwrap_or(-1);
        let config = configs.iter().copied().find(|&c| bits(c, egl::RED_SIZE) == 8 && bits(c, egl::ALPHA_SIZE) == 0).ok_or("no EGL config with 8 bits per color and no alpha")?;
        let extensions = api.query_string(Some(display), egl::EXTENSIONS).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let low_priority = low_priority && extensions.contains("EGL_IMG_context_priority");
        let mut attributes = vec![egl::CONTEXT_MAJOR_VERSION, 3, egl::CONTEXT_MINOR_VERSION, 0];
        if low_priority {
            attributes.extend([CONTEXT_PRIORITY_LEVEL, CONTEXT_PRIORITY_LOW]);
        }
        attributes.push(egl::NONE);
        let context = api.create_context(display, config, None, &attributes).map_err(why("eglCreateContext"))?;
        api.make_current(display, None, None, Some(context)).map_err(why("eglMakeCurrent without a surface"))?;
        Ok(Egl { api, display, config, context, low_priority })
    }

    /// OpenGL functions of the context. It must be current, as it is after `new`.
    pub fn gl(&self) -> glow::Context {
        unsafe { glow::Context::from_loader_function(|name| self.api.get_proc_address(name).map_or(std::ptr::null(), |f| f as *const c_void)) }
    }
}

impl Drop for Egl {
    fn drop(&mut self) {
        let _ = self.api.make_current(self.display, None, None, None);
        let _ = self.api.destroy_context(self.display, self.context);
        let _ = self.api.terminate(self.display);
    }
}
