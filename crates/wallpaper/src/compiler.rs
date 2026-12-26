//! Compiles shaders and loads photos on a thread of its own, so that a slow one never stops the other monitors.
//! Its GL context shares programs and textures with the one that draws.
use crate::wake::Wake;
use khronos_egl as gl_api;
use launcher_shader::egl::{Api, Egl, load_gl};
use launcher_shader::follow::numbers;
use launcher_shader::{Choice, Frame, Gallery, Look, Photo, Pointer, Renderer, Shader, Source, careful, date, photo};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

/// What decides which picture it is, apart from numbers: the shader as the user named it, and its photo.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key {
    pub shader: String,
    pub photo: Option<PathBuf>,
}

impl From<&Choice> for Key {
    fn from(c: &Choice) -> Key {
        Key { shader: c.shader.clone(), photo: c.photo.clone() }
    }
}

pub struct Job {
    pub id: u64,
    pub key: Key,
    /// Its settings, and the values that they follow.
    pub choice: Choice,
    pub values: BTreeMap<String, f32>,
    pub look: Look,
    /// The biggest monitor it is for, in pixels.
    pub size: (u32, u32),
}

pub struct Compiled {
    pub source: Source,
    pub shader: Shader,
    pub photo: Option<Photo>,
    /// Milliseconds of the graphics card for each million pixels, guessed.
    pub cost: f64,
}

pub struct Done {
    pub id: u64,
    pub result: Result<Compiled, String>,
}

pub struct Compiler {
    jobs: Sender<Job>,
    pub done: Receiver<Done>,
}

struct Handles(gl_api::Display, gl_api::Context);
// SAFETY: EGL handles may be used from any thread, and the context is current on the new one only.
unsafe impl Send for Handles {}

impl Compiler {
    pub fn start(egl: &Egl, gallery: Gallery, wake: Wake) -> Result<Compiler, String> {
        let handles = Handles(egl.display, egl.shared_context()?);
        let (jobs, asked) = channel::<Job>();
        let (tell, done) = channel();
        let run = move || {
            let Handles(display, context) = { handles };
            // SAFETY: the library is loaded already, this only looks its functions up again.
            let api = unsafe { Api::load_required() }.expect("libEGL is loaded");
            let current = api.make_current(display, None, None, Some(context)).map_err(|e| e.to_string());
            let renderer = current.and_then(|()| Renderer::new(load_gl(&api)));
            while let Ok(job) = asked.recv() {
                let result = match &renderer {
                    // Without this a mistake would end the thread, and everybody after it would wait for an answer.
                    Ok(r) => careful(|| compile(r, &gallery, &job)),
                    Err(e) => Err(format!("The graphics driver gave no second context: {e}")),
                };
                // Compiling a big shader leaves over 100 MB of free but not returned memory behind.
                unsafe { libc::malloc_trim(0) };
                if tell.send(Done { id: job.id, result }).is_err() {
                    break;
                }
                wake.wake();
            }
        };
        std::thread::Builder::new().name("compiler".into()).spawn(run).map_err(|e| e.to_string())?;
        Ok(Compiler { jobs, done })
    }

    pub fn ask(&self, job: Job) {
        let _ = self.jobs.send(job);
    }
}

fn compile(r: &Renderer, gallery: &Gallery, job: &Job) -> Result<Compiled, String> {
    let source = gallery.find(&job.key.shader)?;
    let shader = r.compile(&source)?;
    let params = numbers(&shader.header, &job.choice.params, &job.choice.follow, &job.values);
    let load = || -> Result<(Option<Photo>, f64), String> {
        let file = photo::chosen(&job.key.shader, job.key.photo.as_deref());
        let photo = photo::load_for(r, &shader, file.as_deref(), 2 * job.size.0.max(job.size.1))?;
        let frame = Frame {
            width: job.size.0,
            height: job.size.1,
            time: shader.header.moment(),
            date: date(None),
            scale: 1.0,
            look: &job.look,
            params: &params,
            values: &job.values,
            photo: photo.as_ref(),
            pointer: Pointer::default(),
        };
        // This also makes the driver finish the machine code, which it otherwise does when a shader first draws.
        match r.cost(&shader, &frame) {
            Ok(ms) => Ok((photo, ms * 1e6 / (job.size.0 as f64 * job.size.1 as f64))),
            Err(e) => {
                photo.into_iter().for_each(|p| r.delete_photo(p));
                Err(e)
            }
        }
    };
    let loaded = load();
    // Programs and textures have to be complete before the other context uses them.
    unsafe { glow::HasContext::finish(&r.gl) };
    match loaded {
        Ok((photo, cost)) => Ok(Compiled { source, shader, photo, cost }),
        Err(e) => {
            r.delete(shader);
            Err(e)
        }
    }
}
