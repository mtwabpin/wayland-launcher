//! Bars, lines and dots.
use super::state::range;
use crate::look::{Look, px, zoom};
use gpui_kit::{prelude::*, *};
use launcher_core::Tone;
use launcher_core::page::{ChartKind, Series};

const HEIGHT: f32 = 120.;

/// The colour of each series.
pub fn colour(at: usize, look: &Look) -> Hsla {
    look.tone([Tone::Accent, Tone::Info, Tone::Warn, Tone::Error, Tone::Normal, Tone::Dim][at % 6])
}

pub fn chart(kind: ChartKind, series: &[Series], selected: Option<usize>, look: &Look) -> impl IntoElement + use<> {
    let (series, look) = (series.to_vec(), *look);
    canvas(|_, _, _| {}, move |bounds, _, window, _| paint(bounds, kind, &series, selected, &look, window)).h(px(HEIGHT)).w_full()
}

/// At most five of the names, and how far from the left each belongs, from 0 to 1. With one name for each value they stand below their values,
/// else they are spread from edge to edge.
fn some_names(names: &[String], count: usize) -> Vec<(f32, SharedString)> {
    let some = names.len().min(5);
    let place = |k: usize| {
        let i = if some > 1 { k * (names.len() - 1) / (some - 1) } else { 0 };
        let at = if names.len() == count { (i as f32 + 0.5) / count as f32 } else { k as f32 / (some - 1).max(1) as f32 };
        // Written as one line.
        (at, names[i].replace(['\n', '\r'], " ").into())
    };
    (0..some).map(place).collect()
}

/// The names below a chart. At the edges they stay inside, and one without room is left out.
pub fn names(names: &[String], count: usize) -> impl IntoElement + use<> {
    let names = some_names(names, count);
    let paint = move |bounds: Bounds<Pixels>, _, window: &mut Window, cx: &mut App| {
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let mut free = bounds.left();
        for (at, name) in names {
            let run = style.to_run(name.len());
            let line = window.text_system().shape_line(name, size, &[run], None);
            let most = (bounds.size.width - line.width()).max(px(0.));
            let x = bounds.left() + (bounds.size.width * at - line.width() / 2.).clamp(px(0.), most);
            if x >= free {
                let _ = line.paint(point(x, bounds.top()), bounds.size.height, TextAlign::Left, None, window, cx);
                free = x + line.width() + px(8.);
            }
        }
    };
    canvas(|_, _, _| {}, paint).h(px(19.)).w_full()
}

fn paint(bounds: Bounds<Pixels>, kind: ChartKind, series: &[Series], selected: Option<usize>, look: &Look, window: &mut Window) {
    let count = series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    if count == 0 {
        return;
    }
    let (low, high) = range(kind, series.iter().flat_map(|s| s.values.iter().flatten().copied()));
    // In the pixels of the mockup, which `px` turns into those of the window.
    let of = |v: Pixels| f32::from(v) / zoom();
    // Room for the thickness of a line and for dots.
    let pad = if kind == ChartKind::Bars { 0. } else { 5. };
    let (left, slot) = (of(bounds.left()), of(bounds.size.width) / count as f32);
    let (top, room) = (of(bounds.top()) + pad, of(bounds.size.height) - 2. * pad);
    // Halved first, because the difference of two values can be more than fits.
    let height = |v: f32| top + room * (1. - (v / 2. - low / 2.) / (high / 2. - low / 2.));
    let area = |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
    if let Some(i) = selected.filter(|i| *i < count) {
        let slot = area(left + i as f32 * slot, of(bounds.top()), slot, of(bounds.size.height));
        window.paint_quad(fill(slot, look.surface).corner_radii(px(4.)));
    }
    for (n, s) in series.iter().enumerate() {
        let colour = colour(n, look);
        let values = s.values.iter().enumerate().filter_map(|(i, v)| Some((i, v.filter(|v| v.is_finite())?)));
        match kind {
            ChartKind::Bars => {
                let gap = (slot * 0.25).min(2.);
                let wide = ((slot - gap) / series.len() as f32).max(0.5);
                for (i, v) in values {
                    let (a, b) = (height(v.max(0.)), height(v.min(0.)));
                    let bar = area(left + i as f32 * slot + gap / 2. + n as f32 * wide, a.min(b - 3.), wide, (b - a).max(3.));
                    let colour = if selected.is_none() || selected == Some(i) { colour } else { colour.opacity(0.55) };
                    window.paint_quad(fill(bar, colour).corner_radii(px((wide / 2.).min(3.))));
                }
            }
            ChartKind::Line => {
                let mut path = PathBuilder::stroke(px(2.));
                let there = |i: usize| s.values.get(i).is_some_and(|v| v.is_some_and(f32::is_finite));
                for (i, v) in values {
                    let to = point(px(left + (i as f32 + 0.5) * slot), px(height(v)));
                    if i > 0 && there(i - 1) {
                        path.line_to(to);
                    } else if there(i + 1) {
                        path.move_to(to);
                    } else {
                        // A value without neighbours would be a line without length.
                        window.paint_quad(fill(area(of(to.x) - 1.5, of(to.y) - 1.5, 3., 3.), colour).corner_radii(px(1.5)));
                    }
                    if selected == Some(i) {
                        window.paint_quad(fill(area(of(to.x) - 4., of(to.y) - 4., 8., 8.), colour).corner_radii(px(4.)));
                    }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, colour);
                }
            }
            ChartKind::Dots => {
                for (i, v) in values {
                    let r = if selected == Some(i) { 4.5 } else { 3. };
                    let dot = area(left + (i as f32 + 0.5) * slot - r, height(v) - r, 2. * r, 2. * r);
                    window.paint_quad(fill(dot, colour).corner_radii(px(r)));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::some_names;

    #[test]
    fn names_stand_below_their_values() {
        let numbers = |n: usize| (0..n).map(|i| i.to_string()).collect::<Vec<_>>();
        let places =
            |names: &[String], count| some_names(names, count).into_iter().map(|(at, name)| (at, name.to_string())).collect::<Vec<_>>();
        let day: Vec<_> = [0, 5, 11, 17, 23].map(|i| ((i as f32 + 0.5) / 24., i.to_string())).into();
        assert_eq!(places(&numbers(24), 24), day);
        assert_eq!(places(&numbers(1), 1), [(0.5, "0".to_string())]);
        // Fewer names than values, or more, belong to no value.
        let ends = [(0., "0".to_string()), (0.5, "1".to_string()), (1., "2".to_string())];
        assert_eq!(places(&numbers(3), 24), ends);
        assert_eq!(places(&numbers(1), 24), [(0., "0".to_string())]);
        assert_eq!(places(&[], 24), []);
        assert_eq!(places(&["a\nb".to_string()], 1)[0].1, "a b");
    }
}
