//! App icons: read and drawn at their exact size off the window's thread, then kept.
use crate::panel::Panel;
use gpui_kit::{Context, RenderImage};
use image::{Frame, RgbaImage, imageops::FilterType};
use resvg::{tiny_skia::Pixmap, usvg};
use std::{cell::RefCell, collections::HashMap, path::Path, path::PathBuf, rc::Rc, sync::Arc};

/// None while it is being read, and for good when it can't be.
type Kept = HashMap<(PathBuf, u32), Option<Arc<RenderImage>>>;

#[derive(Clone, Default)]
pub struct Icons(Rc<RefCell<Kept>>);

impl Icons {
    pub fn get(&self, path: &Path, size: u32, cx: &mut Context<Panel>) -> Option<Arc<RenderImage>> {
        let key = (path.to_path_buf(), size);
        if let Some(known) = self.0.borrow().get(&key) {
            return known.clone();
        }
        self.0.borrow_mut().insert(key.clone(), None);
        let (kept, path) = (self.0.clone(), key.0.clone());
        let drawn = cx.background_executor().spawn(async move { std::panic::catch_unwind(|| draw(&path, size)).ok().flatten() });
        cx.spawn(async move |panel, cx| {
            if let Some(image) = drawn.await {
                kept.borrow_mut().insert(key, Some(Arc::new(image)));
                let _ = panel.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
        None
    }
}

fn draw(path: &Path, size: u32) -> Option<RenderImage> {
    if std::fs::metadata(path).ok()?.len() > 16 << 20 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let mut image = if path.extension().is_some_and(|e| e == "svg" || e == "svgz") { svg(&bytes, size)? } else { bitmap(&bytes, size)? };
    image.pixels_mut().for_each(|p| p.0.swap(0, 2)); // GPUI wants BGRA.
    Some(RenderImage::new(vec![Frame::new(image)]))
}

fn svg(bytes: &[u8], size: u32) -> Option<RgbaImage> {
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).ok()?;
    let mut map = Pixmap::new(size, size)?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let scale = size as f32 / w.max(h);
    let place = resvg::tiny_skia::Transform::from_scale(scale, scale)
        .post_translate((size as f32 - w * scale) / 2., (size as f32 - h * scale) / 2.);
    resvg::render(&tree, place, &mut map.as_mut());
    let straight = map.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    });
    RgbaImage::from_raw(size, size, straight.collect())
}

fn bitmap(bytes: &[u8], size: u32) -> Option<RgbaImage> {
    let small = image::load_from_memory(bytes).ok()?.resize(size, size, FilterType::Lanczos3).to_rgba8();
    let mut image = RgbaImage::new(size, size);
    image::imageops::overlay(&mut image, &small, ((size - small.width()) / 2) as i64, ((size - small.height()) / 2) as i64);
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_what_it_can_and_survives_the_rest() {
        let dir = std::env::temp_dir().join(format!("icons-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let wide = file("wide.svg", br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 4"><rect width="8" height="4" fill="#f00"/></svg>"##);
        let image = draw(&wide, 40).unwrap();
        let pixel = |x: usize, y: usize| image.as_bytes(0).unwrap()[(y * 40 + x) * 4..][..4].to_vec();
        assert_eq!((pixel(20, 20), pixel(20, 2)), (vec![0, 0, 255, 255], vec![0, 0, 0, 0]), "red in the middle as BGRA, nothing above");

        let png = dir.join("tall.png");
        RgbaImage::from_pixel(2, 200, image::Rgba([0, 255, 0, 255])).save(&png).unwrap();
        assert_eq!(draw(&png, 40).unwrap().size(0).width.0, 40);

        for (name, bytes) in [("broken.svg", b"<svg".as_slice()), ("empty.png", b""), ("text.png", b"hello")] {
            assert!(draw(&file(name, bytes), 40).is_none(), "{name}");
        }
        assert!(draw(&dir.join("missing.png"), 40).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
