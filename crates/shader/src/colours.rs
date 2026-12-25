//! A theme with the colours of the wallpaper: one dark, one light, made from one small picture of it.
//!
//! The picture is drawn by the wallpaper program (`launcher-wallpaper colours`), once for each wallpaper and only while the theme in use asks for
//! it. It is always drawn in the plain dark theme. If it had the colours of the theme that is made from it, each would change the other for ever.
use crate::thumbs::checksum;
use crate::{Choice, Gallery, Look, Order, Studio, client, photo, why};
use launcher_core::paths;
use launcher_core::theme::Theme;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Enough to know the colours, and a tenth of a thumbnail.
const SIZE: (u32, u32) = (160, 100);
/// Shaders that follow the clock have their night then, as in the small pictures.
const HOUR: f32 = 21.0;
/// More than the answer ever has.
const MAX_ANSWER: u64 = 16 << 10;
/// A large photo takes a second.
const LONGEST: Duration = Duration::from_secs(20);

/// The dark and the light one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Colours(pub Box<[Theme; 2]>);

/// What the other process does, with JSON on standard output.
pub fn make(gallery: &Gallery, choice: &Choice) -> Result<Colours, String> {
    let order = Order {
        shader: choice.shader.clone(),
        size: SIZE,
        params: choice.params.clone(),
        values: BTreeMap::new(),
        photo: choice.photo.clone(),
        look: Look::from(&Theme::plain(false)),
        at: None,
        hour: Some(HOUR),
        transparent: false,
    };
    let (studio, mut pixels) = (Studio::new()?, vec![]);
    let (r, shader) = (&studio.renderer, studio.renderer.compile(&gallery.find(&order.shader)?)?);
    // A photo is only read as large as it is needed.
    let photo = photo::load_for(r, &shader, photo::chosen(&order.shader, order.photo.as_deref()).as_deref(), 2 * SIZE.0)?;
    studio.draw(&order, &shader, photo.as_ref(), |mut rows| {
        pixels.append(&mut rows);
        Ok(())
    })?;
    Ok(of(&pixels))
}

/// Lets the wallpaper program do it, and waits. The picture may come from anywhere, so only that program reads it.
pub fn request(choice: &Choice) -> Result<Colours, String> {
    let choice = serde_json::to_string(choice).map_err(|e| e.to_string())?;
    let program = client::program();
    let child = Command::new(&program).args(["colours", &choice]).stdin(Stdio::null()).stdout(Stdio::piped()).spawn();
    let mut child = child.map_err(|e| format!("Can't start {}: {}", program.display(), why(&e)))?;
    // Its answer fits into the pipe, so it can end before anybody reads it.
    let start = Instant::now();
    let done = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if start.elapsed() < LONGEST => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let mut text = vec![];
    match child.stdout.take().filter(|_| done).map(|out| out.take(MAX_ANSWER).read_to_end(&mut text)) {
        Some(Ok(_)) => serde_json::from_slice(&text).map_err(|e| format!("The colours of the wallpaper: {e}")),
        Some(Err(e)) => Err(why(&e)),
        None => Err("The colours of the wallpaper can't be found".into()),
    }
}

/// Which wallpaper colours belong to: the shader with its text, its settings, and the photo as it is in its file now.
pub fn key(gallery: &Gallery, choice: &Choice) -> String {
    let text = gallery.find(&choice.shader).map(|s| s.text).unwrap_or_default();
    let photo = photo::chosen(&choice.shader, choice.photo.as_deref());
    let file = photo.as_deref().and_then(|p| std::fs::metadata(p).ok()).map(|m| (m.len(), m.modified().ok()));
    // What follows a value has no number here, and the colours don't follow with it.
    let all = format!("{} {:?} {:?} {photo:?} {file:?} {text}", env!("CARGO_PKG_VERSION"), choice.shader, choice.params);
    format!("{:016x}", checksum(all.bytes()))
}

fn file() -> std::path::PathBuf {
    paths::cache().join("wallpaper-colours.json")
}

/// The last ones, if they are for this wallpaper.
pub fn remembered(key: &str) -> Option<Colours> {
    let mut text = vec![];
    std::fs::File::open(file()).ok()?.take(MAX_ANSWER).read_to_end(&mut text).ok()?;
    let (of, colours): (String, Colours) = serde_json::from_slice(&text).ok()?;
    (of == key).then_some(colours)
}

/// If that doesn't work, they are worked out again at the next start.
pub fn remember(key: &str, colours: &Colours) {
    let _ = paths::private(&paths::cache());
    if let Ok(text) = serde_json::to_vec(&(key, colours)) {
        let _ = std::fs::write(file(), text);
    }
}

/// What a picture is about. Hues are in degrees, as in OKLCH, where the same numbers look equally bright and colourful in every hue.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seed {
    hue: f32,
    /// 0: a grey picture. 1: a colourful one.
    colourful: f32,
    /// Another hue that is clearly there, or one that goes with the first.
    second: f32,
}

/// The themes for a picture: red, green, blue, alpha.
pub fn of(pixels: &[u8]) -> Colours {
    let seed = seed(pixels);
    Colours(Box::new([theme(seed, false), theme(seed, true)]))
}

/// Hues in steps of 10 degrees.
const STEPS: usize = 36;
/// Less colour than this is grey to the eye.
const GREY: f32 = 0.02;

fn seed(pixels: &[u8]) -> Seed {
    let middle = |i: usize| (i as f32 + 0.5) * 360.0 / STEPS as f32;
    // How much there is of each step, and how far from its middle.
    let (mut weight, mut beside, mut all, mut count) = ([0f32; STEPS], [0f32; STEPS], 0.0, 0f32);
    for p in pixels.chunks_exact(4) {
        let [l, c, h] = lch([p[0], p[1], p[2]]);
        count += 1.0;
        // What is almost black or white has a hue in numbers only.
        if c < GREY || !(0.12..0.98).contains(&l) {
            continue;
        }
        // A small red lantern in a grey night is what people see first, so strong colours count more than their area.
        let w = c * c;
        all += w;
        let step = (h / 360.0 * STEPS as f32) as usize % STEPS;
        weight[step] += w;
        beside[step] += w * (h - middle(step));
    }
    let mean = (all / count.max(1.0)).sqrt();
    // With its neighbours, so that a hue on the border of two steps isn't half as strong.
    let near: [f32; STEPS] = std::array::from_fn(|i| {
        let at = |d: usize| weight[(i + STEPS + d - 2) % STEPS];
        0.5 * at(0) + at(1) + at(2) + at(3) + 0.5 * at(4)
    });
    let best = |allowed: &dyn Fn(usize) -> bool| {
        (0..STEPS).filter(|i| allowed(*i)).max_by(|a, b| near[*a].total_cmp(&near[*b])).filter(|i| near[*i] > 0.0)
    };
    // The hue itself is the mean of these five steps. The strongest alone would be up to a step beside it.
    let mean_hue = |i: usize| {
        let near = (0..5).map(|d| ((i + STEPS + d - 2) % STEPS, (d as f32 - 2.0) * 360.0 / STEPS as f32));
        let (sum, weights) = near.fold((0.0, 0.0), |(s, w), (step, far)| (s + weight[step] * far + beside[step], w + weight[step]));
        (middle(i) + sum / weights).rem_euclid(360.0)
    };
    let Some(first) = best(&|_| true) else { return Seed { hue: 250.0, colourful: 0.0, second: 250.0 } };
    let apart = |a: usize, b: usize| (a + STEPS - b) % STEPS;
    let other = best(&|i| (5..=STEPS - 5).contains(&apart(i, first))).filter(|i| near[*i] > 0.12 * near[first]);
    let hue = mean_hue(first);
    Seed { hue, colourful: ((mean - 0.008) / 0.05).clamp(0.0, 1.0), second: other.map_or((hue + 60.0) % 360.0, mean_hue) }
}

/// What the numbers aim at: brightness and colour of each role, and what moves away from them until it can be read.
fn theme(seed: Seed, light: bool) -> Theme {
    let Seed { hue, second, colourful } = seed;
    let of = |l: f32, c: f32, h: f32| rgb(l, c * colourful, h);
    // Yellow and green look more colourful than blue at the same number, so a background in them needs less.
    let tint = if (60.0..200.0).contains(&hue) { 0.7 } else { 1.0 };
    let mut t = if light {
        Theme {
            bg: of(0.965, 0.014 * tint, hue),
            surface: of(0.895, 0.034 * tint, hue),
            fg: of(0.27, 0.03, hue),
            dim: of(0.47, 0.035, hue),
            accent: of(0.47, 0.13, hue),
            good: rgb(0.48, 0.12, 145.0),
            warn: rgb(0.51, 0.11, 75.0),
            error: rgb(0.50, 0.18, 27.0),
            info: of(0.47, 0.11, second),
            ..Theme::plain(true)
        }
    } else {
        Theme {
            bg: of(0.195, 0.02 * tint, hue),
            surface: of(0.30, 0.035 * tint, hue),
            fg: of(0.94, 0.015, hue),
            dim: of(0.75, 0.03, hue),
            accent: of(0.82, 0.12, hue),
            good: rgb(0.80, 0.14, 145.0),
            warn: rgb(0.84, 0.13, 80.0),
            error: rgb(0.72, 0.16, 25.0),
            info: of(0.80, 0.10, second),
            ..Theme::plain(false)
        }
    };
    // Without any colour, what can be clicked is only brighter than the text beside it.
    if colourful < 0.15 {
        t.accent = if light { rgb(0.20, 0.0, 0.0) } else { rgb(0.99, 0.0, 0.0) };
    }
    readable(&mut t);
    t
}

/// Makes what can't be read darker or lighter until it can.
fn readable(t: &mut Theme) {
    let step = if t.light { -0.01 } else { 0.01 };
    // Each round moves one colour by a hundredth, and black and white can always be read on these backgrounds.
    for _ in 0..9 * 100 {
        let Some((name, ..)) = t.unreadable().first().copied() else { return };
        let Some(colour) = t.colour(name) else { return };
        let [l, c, h] = lch([(*colour >> 16) as u8, (*colour >> 8) as u8, *colour as u8]);
        *colour = rgb((l + step).clamp(0.0, 1.0), c, h);
    }
}

/// Brightness, colour and hue (OKLCH, Björn Ottosson, public domain) of red, green and blue.
fn lch(c: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = c.map(|v| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    let l = (0.412_221_47 * r + 0.536_332_54 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let bb = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    [0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s, a.hypot(bb), bb.atan2(a).to_degrees().rem_euclid(360.0)]
}

/// The other way. A colour that no screen can show loses colour, not brightness.
fn rgb(l: f32, c: f32, h: f32) -> u32 {
    let (sin, cos) = h.to_radians().sin_cos();
    let linear = |c: f32| {
        let (a, b) = (c * cos, c * sin);
        let ll = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let m = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let s = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        [
            4.076_741_7 * ll - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * ll + 2.609_757_4 * m - 0.341_319_38 * s,
            -0.004_196_086_3 * ll - 0.703_418_6 * m + 1.707_614_7 * s,
        ]
    };
    let shown = |v: &[f32; 3]| v.iter().all(|v| (-0.0005..=1.0005).contains(v));
    let tries = (0..=20).map(|i| linear(c * (1.0 - i as f32 / 20.0)));
    let v = tries.into_iter().find(shown).unwrap_or(linear(0.0));
    let part = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        let v = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (v * 255.0).round() as u32
    };
    part(v[0]) << 16 | part(v[1]) << 8 | part(v[2])
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::theme::contrast;

    fn picture(parts: &[(u32, usize)]) -> Vec<u8> {
        parts.iter().flat_map(|&(c, n)| [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255].repeat(n)).collect()
    }

    fn of_colour(c: u32) -> [f32; 3] {
        lch([(c >> 16) as u8, (c >> 8) as u8, c as u8])
    }

    /// The smaller way around the circle.
    fn apart(a: f32, b: f32) -> f32 {
        ((a - b).abs() % 360.0).min(360.0 - (a - b).abs() % 360.0)
    }

    #[test]
    fn colours_go_there_and_back() {
        for c in [0, 0xffffff, 0x1d2021, 0x8ec07c, 0xff0000, 0x0000ff, 0x123456] {
            let [l, k, h] = of_colour(c);
            let back = rgb(l, k, h);
            let far = [16, 8, 0].map(|s| (c >> s & 255).abs_diff(back >> s & 255)).into_iter().max().unwrap();
            assert!(far <= 1, "{c:06x} became {back:06x}");
        }
        // More colour than there is: as bright, less colourful.
        assert!((of_colour(rgb(0.8, 0.4, 260.0))[0] - 0.8).abs() < 0.01);
    }

    #[test]
    fn everything_can_be_read_whatever_the_picture_is() {
        let mut pictures = vec![vec![], picture(&[(0, 9)]), picture(&[(0xffffff, 9)]), picture(&[(0x808080, 9)]), vec![1, 2, 3]];
        // Every hue: dark, middle, bright, pale and strong.
        for h in (0..360).step_by(8) {
            for (l, c) in [(0.15, 0.05), (0.3, 0.1), (0.6, 0.03), (0.6, 0.2), (0.9, 0.1), (0.97, 0.03)] {
                pictures.push(picture(&[(rgb(l, c, h as f32), 9)]));
            }
        }
        for p in &pictures {
            let Colours(both) = of(p);
            for (t, light) in both.iter().zip([false, true]) {
                assert_eq!((t.unreadable(), t.light), (vec![], light), "{t:06x?}");
                // The background stays one, and the row that is chosen can be seen.
                assert!(if light { of_colour(t.bg)[0] > 0.93 } else { of_colour(t.bg)[0] < 0.23 }, "{t:06x?}");
                assert!(contrast(t.bg, t.surface) > 1.15, "{t:06x?}");
                assert!(contrast(t.fg, t.bg) > 10.0, "{t:06x?}");
            }
        }
    }

    #[test]
    fn a_colourful_picture_gives_its_colour() {
        // A blue sea with a small orange sun, and a lot of black.
        let sea = of(&picture(&[(0x1f5f9f, 500), (0xff9030, 60), (0x000000, 400)]));
        let Colours(both) = &sea;
        for t in both.iter() {
            assert!(apart(of_colour(t.accent)[2], of_colour(0x1f5f9f)[2]) < 12.0, "{t:06x?}");
            assert!(apart(of_colour(t.info)[2], of_colour(0xff9030)[2]) < 14.0, "{t:06x?}");
            assert!(of_colour(t.accent)[1] > 0.06 && of_colour(t.bg)[1] > 0.005, "{t:06x?}");
            // These mean something, so they are the same everywhere.
            assert!(apart(of_colour(t.error)[2], 26.0) < 6.0 && apart(of_colour(t.good)[2], 145.0) < 6.0, "{t:06x?}");
        }
        // The same picture gives the same, and one pixel more or less changes nothing that anybody sees.
        assert_eq!(sea, of(&picture(&[(0x1f5f9f, 500), (0xff9030, 60), (0x000000, 400)])));
        assert_eq!(sea, of(&picture(&[(0x1f5f9f, 501), (0xff9030, 60), (0x000000, 400)])));
    }

    #[test]
    fn a_grey_picture_stays_grey() {
        let Colours(both) = of(&picture(&[(0x202020, 500), (0x909090, 500), (0xf0f0f0, 100)]));
        for t in both.iter() {
            for c in [t.bg, t.surface, t.fg, t.dim, t.accent, t.info] {
                assert!(of_colour(c)[1] < 0.004, "{c:06x}");
            }
            // It can still be told from the text beside it.
            assert!(contrast(t.accent, t.bg) > contrast(t.fg, t.bg), "{t:06x?}");
        }
    }

    #[test]
    fn a_small_red_lantern_counts_in_a_grey_night() {
        let Colours(both) = of(&picture(&[(0x23262b, 940), (0xd02818, 60)]));
        assert!(apart(of_colour(both[0].accent)[2], of_colour(0xd02818)[2]) < 12.0, "{both:06x?}");
    }
}
