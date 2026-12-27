//! App icons and pictures: read and drawn at their exact size off the window's thread, then kept. Any program can install an icon, so the
//! files are not trusted: they can't name other files, and their size is limited.
use gpui_kit::RenderImage;
use image::{Frame, ImageReader, Limits, RgbaImage, imageops::FilterType};
use launcher_core::{Icon, Item, Kind, lock};
use resvg::{tiny_skia::Pixmap, usvg};
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{Cursor, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, mpsc};

/// How many of the most used apps are shown.
pub const APPS: usize = 8;
/// For the pictures that are read before the scale of the screen is known: enough for twice the size they are shown in.
const FIRST: Room = Room::Square(84);

/// A picture, as far as it is there.
#[derive(Clone)]
pub enum Picture {
    Reading,
    Ready(Arc<RenderImage>),
    /// The file is gone or broken.
    None,
}

impl Picture {
    pub fn ready(self) -> Option<Arc<RenderImage>> {
        if let Picture::Ready(image) = self { Some(image) } else { None }
    }
}

/// The space for a picture, in pixels of the screen.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Room {
    /// A square, which the picture fills or stands in the middle of.
    Square(u32),
    /// At most this wide and high. A small picture stays small.
    Within(u32, u32),
}

#[derive(Clone)]
pub struct Icons(Arc<Shared>);

struct Shared {
    kept: Mutex<HashMap<(PathBuf, Room), Picture>>,
    /// Says that there is another picture to show.
    news: async_channel::Sender<()>,
    /// The apps for the first window and the number of the search that found them. None once that window is there.
    first: Mutex<Option<(u64, Vec<Item>)>>,
}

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
    /// Something arrives in the channel whenever there is another picture to show.
    pub fn new() -> (Icons, async_channel::Receiver<()>) {
        let (news, receiver) = async_channel::unbounded();
        (Icons(Arc::new(Shared { kept: Mutex::default(), news, first: Mutex::new(Some((0, vec![]))) })), receiver)
    }

    pub fn get(&self, path: &Path, room: Room) -> Picture {
        let key = (path.to_path_buf(), room);
        let mut kept = lock(&self.0.kept);
        match kept.get(&key) {
            Some(Picture::Reading) => {}
            Some(known) => return known.clone(),
            None => {
                kept.insert(key.clone(), Picture::Reading);
                let shared = self.0.clone();
                let job = move || {
                    let image = std::panic::catch_unwind(|| draw(&key.0, key.1)).ok().flatten();
                    lock(&shared.kept).insert(key, image.map_or(Picture::None, |i| Picture::Ready(Arc::new(i))));
                    let _ = shared.news.try_send(());
                };
                if WORK.send(Box::new(job)).is_err() {
                    kept.insert((path.to_path_buf(), room), Picture::None);
                    return Picture::None;
                }
            }
        }
        // Until then, one of another size is better than none.
        let square = |r: &Room| matches!(r, Room::Square(_));
        let other = kept.iter().find(|((p, r), picture)| p == path && square(r) && matches!(picture, Picture::Ready(_)));
        other.filter(|_| square(&room)).map_or(Picture::Reading, |(_, picture)| picture.clone())
    }

    /// Making the first window keeps its thread busy for some hundred milliseconds, and nothing it is sent arrives until then. So the thread that
    /// passes the results on also gets their pictures ready, if they are `shown`.
    pub fn prepare(&self, search: u64, items: &[Item], shown: bool) {
        if let Some(first) = &mut *lock(&self.0.first) {
            let apps: Vec<Item> = items.iter().filter(|i| i.kind == Kind::App).take(APPS).cloned().collect();
            for app in apps.iter().filter(|_| shown) {
                if let Icon::File(path) = &app.icon {
                    self.get(path, FIRST);
                }
            }
            *first = (search, apps);
        }
    }

    /// For the first window: what this search has found so far.
    pub fn prepared(&self, search: u64) -> Option<Vec<Item>> {
        lock(&self.0.first).take().filter(|first| first.0 == search).map(|first| first.1)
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
    use launcher_core::Action;

    #[test]
    fn the_first_window_finds_its_apps_ready() {
        let dir = std::env::temp_dir().join(format!("icons-first-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (good, bad) = (dir.join("good.png"), dir.join("bad.png"));
        RgbaImage::from_pixel(64, 64, image::Rgba([0, 255, 0, 255])).save(&good).unwrap();
        std::fs::write(&bad, "x").unwrap();
        let item = |id: &str, kind, icon: Icon| Item {
            id: id.into(),
            title: id.into(),
            subtitle: String::new(),
            icon,
            kind,
            matched: vec![],
            score: 0,
            action: Action::Fill(String::new()),
            more: vec![],
            provider: String::new(),
            choice: Default::default(),
        };
        let items = [
            item("a", Kind::App, Icon::File(good.clone())),
            item("web", Kind::Web, Icon::None),
            item("b", Kind::App, Icon::File(bad.clone())),
            item("c", Kind::App, Icon::Builtin(String::new())),
        ];
        let (icons, news) = Icons::new();
        icons.prepare(1, &[], true);
        icons.prepare(2, &items, true);
        news.recv_blocking().unwrap();
        news.recv_blocking().unwrap();
        // In the size of the screen it isn't there yet, but in another one.
        let wide = |p: Picture| p.ready().map(|i| i.size(0).width.0);
        assert_eq!(wide(icons.get(&good, Room::Square(53))), Some(84));
        news.recv_blocking().unwrap();
        assert_eq!(wide(icons.get(&good, Room::Square(53))), Some(53));
        assert!(matches!(icons.get(&good, Room::Within(300, 300)), Picture::Reading), "a picture in the log is no icon");
        assert!(matches!(icons.get(&bad, FIRST), Picture::None) && matches!(icons.get(&bad, Room::Square(53)), Picture::Reading));
        let ids = |apps: Option<Vec<Item>>| apps.map(|a| a.into_iter().map(|i| i.id).collect::<Vec<_>>());
        assert_eq!(ids(icons.prepared(2)).unwrap(), ["a", "b", "c"]);
        icons.prepare(3, &items, true);
        assert_eq!(ids(icons.prepared(3)), None, "only once");
        let (icons, _news) = Icons::new();
        icons.prepare(1, &items, true);
        assert_eq!(ids(icons.prepared(2)), None, "of an older search");
        let (icons, _news) = Icons::new();
        icons.prepare(1, &items, false);
        assert!(lock(&icons.0.kept).is_empty(), "nobody sees them, so no file is read");
        assert_eq!(ids(icons.prepared(1)).unwrap().len(), 3, "but an example can name one");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn draws_what_it_can_and_survives_the_rest() {
        let dir = std::env::temp_dir().join(format!("icons-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let wide = file(
            "wide.svg",
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 4"><rect width="8" height="4" fill="#f00"/></svg>"##,
        );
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
