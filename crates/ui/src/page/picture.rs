//! Unpacks the pictures of a page. That happens off the window's thread, and one after the other, because a small file can need a lot of memory.
use super::{Open, state::State};
use crate::icons::{Room, bitmap};
use crate::panel::Panel;
use gpui_kit::{App, AppContext, Context, RenderImage, Task};
use image::{DynamicImage, Frame, imageops::FilterType};
use launcher_core::page::{Body, Picture as File};
use std::{collections::HashMap, sync::Arc};

/// Twice the space there is, for screens with a scale of 200%.
const ROOM: Room = Room::Within(1680, 1240);
/// Pictures in a gallery are cut to one shape.
const TILE: (u32, u32) = (480, 300);

#[derive(Default)]
pub struct Pictures {
    /// By card, or by `tile`.
    all: HashMap<String, Picture>,
    /// Runs until all are there.
    work: Option<Task<()>>,
}

#[derive(Default)]
pub struct Picture {
    pub image: Option<Arc<RenderImage>>,
    pub broken: bool,
    /// Which file this is.
    file: Option<File>,
    /// How often it was unpacked, so that one that changes all the time doesn't hold up the others.
    times: u64,
}

/// The name of a picture in a gallery. No id of a card has a zero in it.
pub fn tile(card: &str, id: &str) -> String {
    format!("{card}\0{id}")
}

fn files(state: &State) -> Vec<(String, &File)> {
    let mut all = vec![];
    for card in &state.page.cards {
        match &card.body {
            Body::Image(file) => all.push((card.id.clone(), file)),
            Body::Gallery { tiles, .. } => all.extend(tiles.iter().filter_map(|t| Some((tile(&card.id, &t.id), t.picture.as_ref()?)))),
            _ => {}
        }
    }
    all
}

impl Pictures {
    pub fn get(&self, name: &str) -> Option<&Picture> {
        self.all.get(name)
    }

    /// The graphics card keeps a picture until it is told not to.
    pub fn drop(self, cx: &mut App) {
        self.all.into_values().filter_map(|p| p.image).for_each(|i| cx.drop_image(i, None));
    }

    fn next(&self, state: &State) -> Option<(String, File)> {
        let same = |a: &File, b: &File| Arc::ptr_eq(&a.0, &b.0) || a == b;
        let new =
            files(state).into_iter().filter(|(name, file)| !self.get(name).and_then(|p| p.file.as_ref()).is_some_and(|f| same(f, file)));
        new.min_by_key(|(name, _)| self.get(name).map_or(0, |p| p.times)).map(|(name, file)| (name, file.clone()))
    }
}

impl Panel {
    /// Unpack what is new on the page. The old picture stays until the new one is ready.
    pub(super) fn page_pictures(&mut self, cx: &mut Context<Self>) {
        let Some(Open { state, pictures, .. }) = &mut self.page else { return };
        let files = files(state);
        let old: Vec<Picture> = pictures.all.extract_if(|name, _| !files.iter().any(|f| f.0 == *name)).map(|p| p.1).collect();
        old.into_iter().filter_map(|p| p.image).for_each(|i| cx.drop_image(i, None));
        if pictures.work.is_some() || files.is_empty() {
            return;
        }
        pictures.work = Some(cx.spawn(async move |panel, cx| {
            let next = |panel: &mut Panel, _: &mut Context<Panel>| {
                let open = panel.page.as_mut()?;
                let next = open.pictures.next(&open.state);
                if next.is_none() {
                    open.pictures.work = None;
                }
                next
            };
            while let Ok(Some((name, file))) = panel.update(cx, next) {
                let (bytes, small) = (file.clone(), name.contains('\0'));
                let image = cx.background_spawn(async move { std::panic::catch_unwind(|| unpack(&bytes.0, small)).ok().flatten() }).await;
                let done = panel.update(cx, |panel, cx| {
                    let Some(open) = &mut panel.page else { return };
                    let p = open.pictures.all.entry(name).or_default();
                    let new = Picture { broken: image.is_none(), image: image.map(Arc::new), file: Some(file), times: p.times + 1 };
                    std::mem::replace(p, new).image.into_iter().for_each(|i| cx.drop_image(i, None));
                    cx.notify();
                });
                if done.is_err() {
                    return;
                }
            }
        }));
    }
}

fn unpack(bytes: &[u8], small: bool) -> Option<RenderImage> {
    let mut image = bitmap(bytes, ROOM)?;
    if small {
        image = DynamicImage::from(image).resize_to_fill(TILE.0, TILE.1, FilterType::Triangle).into_rgba8();
    }
    image.pixels_mut().for_each(|p| p.0.swap(0, 2)); // GPUI wants BGRA.
    Some(RenderImage::new(vec![Frame::new(image)]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tall_picture_is_cut_for_a_gallery() {
        let mut file = std::io::Cursor::new(vec![]);
        image::RgbaImage::from_pixel(30, 600, image::Rgba([255, 0, 0, 255])).write_to(&mut file, image::ImageFormat::Png).unwrap();
        let size = |small| unpack(file.get_ref(), small).unwrap().size(0);
        assert_eq!((size(true).width.0, size(true).height.0), (480, 300));
        assert_eq!((size(false).width.0, size(false).height.0), (30, 600));
        assert!(unpack(b"not a picture", true).is_none());
    }
}
