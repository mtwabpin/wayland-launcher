//! The live GLSL card: takes pictures from our own renderer (`gl.rs`) and shows them in GPUI.

use crate::{
    args::{Args, CardPath},
    gl::{FrameCost, Renderer},
    stats,
};
use anyhow::Result;
use gpui_kit::{prelude::*, *};
use image::{Frame, RgbaImage};
use std::{
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

const SHADERS: [(&str, &str); 2] =
    [("rain", include_str!("../shaders/rain.frag")), ("mountains", include_str!("../shaders/mountains.frag"))];

/// What one picture cost, in milliseconds: our renderer, then the hand-over to GPUI.
#[derive(Default)]
pub struct Costs {
    draw: Vec<f64>,
    wait: Vec<f64>,
    copy: Vec<f64>,
    hand: Vec<f64>,
    pub at: Vec<u64>,
}

pub struct Card {
    renderer: Renderer,
    size: Size<DevicePixels>,
    path: CardPath,
    start: Instant,
    image: Option<Arc<RenderImage>>,
    #[cfg(feature = "fast")]
    texture: Option<DynamicTexture>,
    #[cfg(feature = "fast")]
    shared: Option<crate::dmabuf::Shared>,
    #[cfg(feature = "fast")]
    pixels: Vec<u8>,
    pub costs: Costs,
    _clock: Task<()>,
}

impl Card {
    pub fn open(args: &Rc<Args>, window: &mut Window, cx: &mut App) -> Result<Entity<Self>> {
        let (w, h) = args.card.unwrap_or((400, 250));
        let source = SHADERS.iter().find(|(name, _)| *name == args.shader).map_or(SHADERS[0].1, |(_, s)| s);
        let renderer = Renderer::new(source, w as i32, h as i32)?;
        if !args.quiet {
            println!("card {w}x{h} {:?} compile_ms={:.1} {}", args.path, renderer.compile.as_secs_f64() * 1e3, renderer.describe());
        }
        let (path, fps) = (args.path, args.fps);
        Ok(cx.new(|cx| Self::new(renderer, path, fps, size(DevicePixels(w as i32), DevicePixels(h as i32)), window, cx)))
    }

    fn new(renderer: Renderer, path: CardPath, fps: u32, size: Size<DevicePixels>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // A clock without drift. Frames that come too late are skipped, not caught up on.
        let step = Duration::from_secs_f64(1. / fps.max(1) as f64);
        let clock = cx.spawn_in(window, async move |this, cx| {
            let start = Instant::now();
            let mut n = 1u32;
            loop {
                let elapsed = start.elapsed();
                n = n.max((elapsed.as_secs_f64() / step.as_secs_f64()) as u32 + 1);
                cx.background_executor().timer((step * n).saturating_sub(elapsed)).await;
                n += 1;
                let alive = this.update_in(cx, |this, window, cx| {
                    if let Err(error) = this.step(window, cx) {
                        eprintln!("card: {error:#}");
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        Self {
            renderer,
            size,
            path,
            start: Instant::now(),
            image: None,
            #[cfg(feature = "fast")]
            texture: None,
            #[cfg(feature = "fast")]
            shared: None,
            #[cfg(feature = "fast")]
            pixels: Vec::new(),
            costs: Costs::default(),
            _clock: clock,
        }
    }

    /// Makes the next picture and gives it to GPUI.
    fn step(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let time = 14. + self.start.elapsed().as_secs_f32();
        let Some((cost, hand)) = (match self.path {
            CardPath::Image => self.step_image(time, window, cx)?,
            #[cfg(feature = "fast")]
            CardPath::Dynamic => self.step_dynamic(time, window)?,
            #[cfg(feature = "fast")]
            CardPath::Dmabuf => self.step_dmabuf(time, window, cx)?,
            #[cfg(not(feature = "fast"))]
            _ => None,
        }) else {
            return Ok(());
        };
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        self.costs.draw.push(ms(cost.draw));
        self.costs.wait.push(ms(cost.wait));
        self.costs.copy.push(ms(cost.copy));
        self.costs.hand.push(ms(hand));
        self.costs.at.push(stats::now_ns());
        Ok(())
    }

    /// A new image every time. GPUI keys its atlas by image, so the old one must be dropped by hand.
    fn step_image(&mut self, time: f32, window: &mut Window, cx: &mut Context<Self>) -> Result<Option<(FrameCost, Duration)>> {
        let mut pixels = Vec::new();
        let Some(cost) = self.renderer.readback(time, &mut pixels)? else { return Ok(None) };
        let start = Instant::now();
        let (w, h) = (self.size.width.0 as u32, self.size.height.0 as u32);
        // GPUI wants BGRA in this RGBA type, which is what the renderer wrote.
        let Some(picture) = RgbaImage::from_raw(w, h, pixels) else { return Ok(None) };
        if let Some(old) = self.image.replace(Arc::new(RenderImage::new([Frame::new(picture)]))) {
            window.drop_image(old)?;
        }
        cx.notify();
        Ok(Some((cost, start.elapsed())))
    }

    #[cfg(feature = "fast")]
    fn step_dynamic(&mut self, time: f32, window: &mut Window) -> Result<Option<(FrameCost, Duration)>> {
        let Some(cost) = self.renderer.readback(time, &mut self.pixels)? else { return Ok(None) };
        let start = Instant::now();
        let stride = self.size.width.0 as u32 * 4;
        match self.texture {
            None => {
                self.texture = Some(window.create_dynamic_texture(self.size, &self.pixels, stride)?);
                window.refresh();
            }
            Some(texture) => {
                let all = Bounds { origin: point(DevicePixels(0), DevicePixels(0)), size: self.size };
                window.update_dynamic_texture(texture, all, &self.pixels, stride)?;
            }
        }
        Ok(Some((cost, start.elapsed())))
    }

    #[cfg(feature = "fast")]
    fn step_dmabuf(&mut self, time: f32, window: &mut Window, cx: &mut Context<Self>) -> Result<Option<(FrameCost, Duration)>> {
        if self.shared.is_none() {
            self.shared = Some(crate::dmabuf::Shared::import(self.renderer.export()?, self.size)?);
            cx.notify();
        }
        let Some((index, cost)) = self.renderer.draw_shared(time)? else { return Ok(None) };
        let start = Instant::now();
        if let Some(shared) = &self.shared {
            shared.show(index, window)?;
        }
        Ok(Some((cost, start.elapsed())))
    }

    pub fn report(&self, skip: usize) -> String {
        let cut = |v: &Vec<f64>| stats::summary(&v[skip.min(v.len())..]);
        format!(
            "card_draw_ms {}\ncard_wait_ms {}\ncard_copy_ms {}\ncard_hand_ms {}",
            cut(&self.costs.draw),
            cut(&self.costs.wait),
            cut(&self.costs.copy),
            cut(&self.costs.hand)
        )
    }
}

impl Render for Card {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // One texture pixel is one screen pixel at any scale.
        let scale = window.scale_factor();
        let (w, h) = (self.size.width.0 as f32 / scale, self.size.height.0 as f32 / scale);
        let image = self.image.clone();
        #[cfg(feature = "fast")]
        let texture = self.texture;
        #[cfg(feature = "fast")]
        let shared = self.shared.as_ref().map(|shared| shared.painter());
        div().w(px(w)).h(px(h)).rounded(px(10.)).overflow_hidden().child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let painted = match image {
                        Some(image) => window.paint_image(bounds, bounds, Corners::all(px(10.)), image, 0, false),
                        None => Ok(()),
                    };
                    #[cfg(feature = "fast")]
                    let painted = painted
                        .and_then(|()| texture.map_or(Ok(()), |texture| window.paint_dynamic_texture(bounds, texture)))
                        .and_then(|()| shared.map_or(Ok(()), |shared| shared.paint(window, bounds)));
                    if let Err(error) = painted {
                        eprintln!("card paint: {error:#}");
                    }
                },
            )
            .size_full(),
        )
    }
}
