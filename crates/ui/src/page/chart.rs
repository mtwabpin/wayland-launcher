//! Bars, lines and dots.
use super::state::range;
use crate::look::Look;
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

fn paint(bounds: Bounds<Pixels>, kind: ChartKind, series: &[Series], selected: Option<usize>, look: &Look, window: &mut Window) {
    let count = series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    if count == 0 {
        return;
    }
    let (low, high) = range(kind, series.iter().flat_map(|s| s.values.iter().flatten().copied()));
    // Room for the thickness of a line and for dots.
    let pad = if kind == ChartKind::Bars { 0. } else { 5. };
    let (left, slot) = (f32::from(bounds.left()), f32::from(bounds.size.width) / count as f32);
    let (top, room) = (f32::from(bounds.top()) + pad, f32::from(bounds.size.height) - 2. * pad);
    // Halved first, because the difference of two values can be more than fits.
    let height = |v: f32| top + room * (1. - (v / 2. - low / 2.) / (high / 2. - low / 2.));
    let area = |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
    if let Some(i) = selected.filter(|i| *i < count) {
        let slot = area(left + i as f32 * slot, f32::from(bounds.top()), slot, f32::from(bounds.size.height));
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
                        window.paint_quad(fill(area(f32::from(to.x) - 1.5, f32::from(to.y) - 1.5, 3., 3.), colour).corner_radii(px(1.5)));
                    }
                    if selected == Some(i) {
                        window.paint_quad(fill(area(f32::from(to.x) - 4., f32::from(to.y) - 4., 8., 8.), colour).corner_radii(px(4.)));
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
