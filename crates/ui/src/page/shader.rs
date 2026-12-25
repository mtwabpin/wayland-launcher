//! Moving pictures of a page. The wallpaper program draws them in a process of their own, so a shader can't stop the window. It draws the next
//! frame only when the last one has been on the screen.
use super::Open;
use crate::panel::Panel;
use gpui_kit::{App, AppContext, AsyncApp, Context, RenderImage, Task, WeakEntity, Window};
use image::{Frame, RgbaImage};
use launcher_core::page::Body;
use launcher_shader::{Preview, Scene, Shot};
use std::{collections::HashMap, sync::Arc};

const FPS: f32 = 30.;
/// The provider that is ours and may name files. Others may be plugins.
const OURS: &str = "shaders";

#[derive(Default)]
pub struct Shaders(HashMap<String, Shader>);

pub struct Shader {
    scene: Scene,
    preview: Option<Preview>,
    pub image: Option<Arc<RenderImage>>,
    pub problem: Option<String>,
    /// The picture hasn't been on the screen yet.
    fresh: bool,
    _work: Task<()>,
}

/// What a card asks for, as `shader` and `text` of a scene, or why it can't have it. A plugin that could name files here, for example with
/// "photo:/path", would show pictures it isn't allowed to read.
fn wanted(provider: &str, source: &str) -> Result<(String, Option<String>), String> {
    let name = |c: char| c.is_ascii_alphanumeric() || "-_".contains(c);
    if source.contains("mainImage") {
        return Ok(("this page's shader".into(), Some(source.into())));
    }
    if provider == OURS || (!source.is_empty() && source.len() <= 100 && source.chars().all(name)) {
        return Ok((source.into(), None));
    }
    Err("This isn't a shader: there is no mainImage in it, and it isn't the name of one either.".into())
}

impl Shaders {
    pub fn get(&self, card: &str) -> Option<&Shader> {
        self.0.get(card)
    }
    /// Ends the processes too.
    pub fn drop(self, cx: &mut App) {
        self.0.into_values().filter_map(|s| s.image).for_each(|i| cx.drop_image(i, None));
    }
}

impl Panel {
    /// For each frame of the window: start what is missing, pass on what has changed, and ask for the next pictures. `width` and `height` are
    /// those of a picture.
    pub(super) fn page_shaders(&mut self, width: f32, height: f32, window: &Window, cx: &mut Context<Self>) {
        let theme = self.engine.config().theme.clone();
        let Some(Open { state, shaders, .. }) = &mut self.page else { return };
        let scale = window.scale_factor();
        let gone = |id: &String| !state.page.cards.iter().any(|c| c.id == *id && matches!(c.body, Body::Shader { .. }));
        let old: Vec<Shader> = shaders.0.extract_if(|id, _| gone(id)).map(|s| s.1).collect();
        old.into_iter().filter_map(|s| s.image).for_each(|i| cx.drop_image(i, None));
        for card in &state.page.cards {
            let Body::Shader { source, params } = &card.body else { continue };
            let (shader, text, problem) = match wanted(&state.page.provider, source) {
                Ok((shader, text)) => (shader, text, None),
                Err(e) => (String::new(), None, Some(e)),
            };
            let pixels = |v: f32| (v * scale).round().max(1.) as u32;
            let scene = Scene {
                shader,
                text,
                params: params.clone(),
                values: Default::default(),
                photo: None, // Named after the shader where it is allowed.
                theme: theme.clone(),
                width: pixels(width),
                height: pixels(height),
                scale,
                fps: FPS,
            };
            if let Some(s) = shaders.0.get_mut(&card.id) {
                if std::mem::take(&mut s.fresh)
                    && let Some(p) = &s.preview
                {
                    p.next();
                }
                if s.scene != scene {
                    s.problem = problem;
                    if let Some(p) = s.preview.as_ref().filter(|_| s.problem.is_none())
                        && p.show(&scene)
                        && let Some(old) = s.image.take()
                    {
                        cx.drop_image(old, None); // It shows another shader. The next one is there in a moment.
                    }
                    s.scene = scene;
                }
                continue;
            }
            let work = if problem.is_none() { start(card.id.clone(), cx) } else { Task::ready(()) };
            shaders.0.insert(card.id.clone(), Shader { scene, preview: None, image: None, problem, fresh: false, _work: work });
        }
    }
}

/// Changes a card's shader, and forgets the picture that `act` gives back. False when the card is gone.
fn change(panel: &WeakEntity<Panel>, card: &str, cx: &mut AsyncApp, act: impl FnOnce(&mut Shader) -> Option<Arc<RenderImage>>) -> bool {
    let done = panel.update(cx, |panel, cx| {
        let shader = panel.page.as_mut().and_then(|p| p.shaders.0.get_mut(card))?;
        if let Some(old) = act(shader) {
            cx.drop_image(old, None);
        }
        cx.notify();
        Some(())
    });
    matches!(done, Ok(Some(())))
}

fn start(card: String, cx: &mut Context<Panel>) -> Task<()> {
    cx.spawn(async move |panel, cx| {
        let failed = |e: String| {
            move |s: &mut Shader| {
                s.problem = Some(e);
                None
            }
        };
        let (to, shots) = async_channel::unbounded();
        // Starting a program takes a moment.
        match cx.background_spawn(async move { Preview::start(true, move |shot| drop(to.try_send(shot))) }).await {
            Ok(preview) => change(&panel, &card, cx, |s| {
                preview.show(&s.scene); // As it is by now.
                s.preview = Some(preview);
                None
            }),
            Err(e) => change(&panel, &card, cx, failed(e)),
        };
        let mut buffers = None;
        while let Ok(shot) = shots.recv().await {
            let there = match shot {
                Shot::Buffers { width, height, buffers: new } => {
                    buffers = Some((width, height, Arc::new(new)));
                    true
                }
                Shot::Problem(e) => change(&panel, &card, cx, failed(e)),
                Shot::Frame(n) => {
                    let Some((width, height, buffers)) = buffers.clone() else { continue };
                    let image = cx.background_spawn(async move {
                        let pixels = buffers[n].read(height).ok()?;
                        let rows = pixels.chunks(buffers[n].stride as usize).flat_map(|row| &row[..width as usize * 4]).copied().collect();
                        Some(Arc::new(RenderImage::new(vec![Frame::new(RgbaImage::from_raw(width, height, rows)?)])))
                    });
                    let Some(image) = image.await else { continue };
                    change(&panel, &card, cx, |s| {
                        if !s.preview.as_ref().is_some_and(Preview::right) {
                            return Some(image); // Of the shader before.
                        }
                        (s.fresh, s.problem) = (true, None);
                        s.image.replace(image)
                    })
                }
            };
            if !there {
                return;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_cant_name_files() {
        let files = [
            "photo:/etc/passwd",
            "rain photo:/etc/passwd",
            "/etc/passwd",
            "/tmp/x.frag",
            "../x",
            "~/x",
            "file:///etc/passwd",
            "https://example.org/x",
        ];
        for bad in files.into_iter().chain(["color:#112233", "", "a b", "a\nb"]) {
            assert!(wanted("plugins", bad).is_err(), "{bad}");
        }
        // With the word in it, it is only ever text for the compiler.
        for text in ["void mainImage(out vec4 c, in vec2 p) { c = vec4(1); }", "photo:/etc/mainImage", "rain photo:/home/mainImage.png"] {
            assert_eq!(wanted("plugins", text), Ok(("this page's shader".into(), Some(text.into()))));
        }
        assert_eq!(wanted("plugins", "rain-valley"), Ok(("rain-valley".into(), None)));
        assert_eq!(wanted(OURS, "rain photo:/a b.jpg"), Ok(("rain photo:/a b.jpg".into(), None)));
    }
}
