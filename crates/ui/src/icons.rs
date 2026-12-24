//! App icons and pictures: read and drawn at their exact size off the window's thread, then kept. Any program can install an icon, so the
//! files are not trusted: they can't name other files, and their size is limited.
use crate::panel::Panel;
use gpui_kit::{Context, RenderImage};
use image::{Frame, ImageReader, Limits, RgbaImage, imageops::FilterType};
use resvg::{tiny_skia::Pixmap, usvg};
use std::fs::OpenOptions;
use std::io::{Cursor, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

/// None while it is being read, and for good when it can't be.
type Kept = HashMap<(PathBuf, Room), Option<Arc<RenderImage>>>;

/// The space for a picture, in pixels of the screen.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Room {
    /// A square, which the picture fills or stands in the middle of.
    Square(u32),
    /// At most this wide and high. A small picture stays small.
    Within(u32, u32),
}

#[derive(Clone, Default)]
pub struct Icons(Rc<RefCell<Kept>>);

/// Threads of their own: a picture that takes for ever must not hold up anything but pictures.
static WORK: LazyLock<mpsc::Sender<Box<dyn FnOnce() + Send>>> = LazyLock::new(|| {
    let (send, work) = mpsc::channel::<Box<dyn FnOnce() + Send>>();
    let work = Arc::new(Mutex::new(work));
    for _ in 0..3 {
        let work = work.clone();
        let next = move || work.lock().unwrap().recv();
        let _ = std::thread::Builder::new().name("icons".into()).spawn(move || {
            while let Ok(job) = next() {
                job()
            }
        });
    }
    send
});

impl Icons {
    pub fn get(&self, path: &Path, room: Room, cx: &mut Context<Panel>) -> Option<Arc<RenderImage>> {
        let key = (path.to_path_buf(), room);
        if let Some(known) = self.0.borrow().get(&key) {
            return known.clone();
        }
        self.0.borrow_mut().insert(key.clone(), None);
        let (kept, path) = (self.0.clone(), key.0.clone());
        let (done, drawn) = async_channel::bounded(1);
        let job = move || drop(done.try_send(std::panic::catch_unwind(|| draw(&path, room)).ok().flatten()));
        let _ = WORK.send(Box::new(job));
        cx.spawn(async move |panel, cx| {
            if let Ok(Some(image)) = drawn.recv().await {
                kept.borrow_mut().insert(key, Some(Arc::new(image)));
                let _ = panel.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
        None
    }
}

/// The file, if it is a real one of at most `most` bytes. Opening a pipe or a device could wait or go on for ever.
fn read(path: &Path, most: u64) -> Option<Vec<u8>> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path).ok()?;
    let about = file.metadata().ok()?;
    if !about.is_file() || about.len() > most {
        return None;
    }
    let mut bytes = vec![];
    file.take(most).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

fn draw(path: &Path, room: Room) -> Option<RenderImage> {
    let mut image = match path.extension().and_then(|e| e.to_str()) {
        Some("svg") => svg(&read(path, 4 << 20)?, room)?,
        // Compressed: a small file can hold a thousand times as much.
        Some("svgz") => svg(&read(path, 64 << 10)?, room)?,
        _ => bitmap(&read(path, 32 << 20)?, room)?,
    };
    image.pixels_mut().for_each(|p| p.0.swap(0, 2)); // GPUI wants BGRA.
    Some(RenderImage::new(vec![Frame::new(image)]))
}

fn svg(bytes: &[u8], room: Room) -> Option<RgbaImage> {
    let mut options = usvg::Options::default();
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let tree = usvg::Tree::from_data(bytes, &options).ok()?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let (scale, width, height) = match room {
        Room::Square(side) => (side as f32 / w.max(h), side, side),
        Room::Within(width, height) => {
            let scale = (width as f32 / w).min(height as f32 / h).min(1.);
            (scale, ((w * scale).round() as u32).max(1), ((h * scale).round() as u32).max(1))
        }
    };
    let mut map = Pixmap::new(width, height)?;
    let place = resvg::tiny_skia::Transform::from_scale(scale, scale)
        .post_translate((width as f32 - w * scale) / 2., (height as f32 - h * scale) / 2.);
    resvg::render(&tree, place, &mut map.as_mut());
    let straight = map.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    });
    RgbaImage::from_raw(width, height, straight.collect())
}

pub(crate) fn bitmap(bytes: &[u8], room: Room) -> Option<RgbaImage> {
    let most = if let Room::Square(_) = room { 4096 } else { 8192 };
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(most), Some(most), Some(256 << 20));
    reader.limits(limits);
    let image = reader.decode().ok()?;
    Some(match room {
        Room::Square(side) => {
            let small = image.resize(side, side, FilterType::Lanczos3).to_rgba8();
            let mut image = RgbaImage::new(side, side);
            image::imageops::overlay(&mut image, &small, ((side - small.width()) / 2) as i64, ((side - small.height()) / 2) as i64);
            image
        }
        Room::Within(w, h) if image.width() > w || image.height() > h => image.resize(w, h, FilterType::Lanczos3).to_rgba8(),
        Room::Within(..) => image.to_rgba8(),
    })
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
        let image = draw(&wide, Room::Square(40)).unwrap();
        let pixel = |x: usize, y: usize| image.as_bytes(0).unwrap()[(y * 40 + x) * 4..][..4].to_vec();
        assert_eq!((pixel(20, 20), pixel(20, 2)), (vec![0, 0, 255, 255], vec![0, 0, 0, 0]), "red in the middle as BGRA, nothing above");

        let png = dir.join("tall.png");
        RgbaImage::from_pixel(2, 200, image::Rgba([0, 255, 0, 255])).save(&png).unwrap();
        assert_eq!(draw(&png, Room::Square(40)).unwrap().size(0).width.0, 40);

        for (name, bytes) in [("broken.svg", b"<svg".as_slice()), ("empty.png", b""), ("text.png", b"hello")] {
            assert!(draw(&file(name, bytes), Room::Square(40)).is_none(), "{name}");
        }
        assert!(draw(&dir.join("missing.png"), Room::Square(40)).is_none());
        assert_eq!(draw(&png, Room::Within(40, 100)).unwrap().size(0).map(|v| v.0), gpui_kit::size(1, 100));

        // Files that want to do harm: each of them has to be answered at once.
        let named = br##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 8 8"><image xlink:href="/dev/zero" width="8" height="8"/></svg>"##;
        assert!(draw(&file("names.svg", named), Room::Square(40)).is_some(), "without the picture it names");
        let pipe = dir.join("pipe.png");
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        let huge = dir.join("huge.png");
        image::GrayImage::new(4097, 4).save(&huge).unwrap();
        let started = std::time::Instant::now();
        for path in [&pipe, &huge, Path::new("/dev/zero"), &dir] {
            assert!(draw(path, Room::Square(40)).is_none(), "{}", path.display());
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
