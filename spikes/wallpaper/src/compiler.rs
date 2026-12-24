//! Compiles shaders on a thread of its own, so a slow one never stops the other monitors.
//! The GL context shares its programs with the one that draws.

use crate::shader::{self, Frame, Offscreen, Renderer, Shader, Theme, egl::Egl, host};
use glow::HasContext;
use khronos_egl as egl;
use rustix::fd::OwnedFd;
use std::sync::{Arc, mpsc};

pub struct Done {
    /// The number `ask` was given.
    pub id: u64,
    pub result: Result<Shader, String>,
}

pub struct Compiler {
    ask: mpsc::Sender<(u64, String)>,
    pub done: mpsc::Receiver<Done>,
}

struct Handles(egl::Display, egl::Context);
// EGL handles may be used from any thread. The context is current on only the new one.
unsafe impl Send for Handles {}

impl Compiler {
    /// `wake` is an eventfd that becomes readable when a result is ready.
    pub fn start(egl: &Egl, wake: Arc<OwnedFd>) -> Result<Compiler, String> {
        let attributes = [egl::CONTEXT_MAJOR_VERSION, 3, egl::CONTEXT_MINOR_VERSION, 0, egl::NONE];
        let context = egl.api.create_context(egl.display, egl.config, Some(egl.context), &attributes).map_err(|e| format!("a second GL context: {e}"))?;
        let handles = Handles(egl.display, context);
        let (ask, asked) = mpsc::channel::<(u64, String)>();
        let (tell, done) = mpsc::channel();
        std::thread::Builder::new().name("compiler".into()).spawn(move || {
            let Handles(display, context) = { handles };
            let api = egl::Instance::new(egl::Static);
            let mut renderer = api.make_current(display, None, None, Some(context)).map_err(|e| e.to_string()).and_then(|()| {
                let gl = unsafe { glow::Context::from_loader_function(|n| api.get_proc_address(n).map_or(std::ptr::null(), |f| f as *const _)) };
                Renderer::new(gl)
            });
            while let Ok((id, spec)) = asked.recv() {
                let result = match &mut renderer {
                    Ok(r) => compile(r, &spec),
                    Err(e) => Err(format!("the compiler thread has no GL: {e}")),
                };
                // Compiling a big shader leaves over 100 MB of free but not returned memory behind.
                unsafe { libc::malloc_trim(0) };
                if tell.send(Done { id, result }).is_err() {
                    break;
                }
                let _ = rustix::io::write(&*wake, &1u64.to_ne_bytes());
            }
        }).map_err(|e| e.to_string())?;
        Ok(Compiler { ask, done })
    }

    pub fn ask(&self, id: u64, spec: &str) {
        let _ = self.ask.send((id, spec.into()));
    }
}

fn compile(r: &mut Renderer, spec: &str) -> Result<Shader, String> {
    let (name, source) = shader::load(spec)?;
    let s = r.compile(&name, &source)?;
    // The driver finishes the machine code when a shader first draws. Do that here, on a few pixels.
    let small = Offscreen::new(r, 16, 16)?;
    let frame = Frame { width: 16, height: 16, time: 0.0, date: host::date(None), theme: Theme::named("gruvbox")?, params: &[] };
    r.draw(&s, &frame, None, false);
    unsafe { r.gl.finish() };
    small.delete(r);
    Ok(s)
}
