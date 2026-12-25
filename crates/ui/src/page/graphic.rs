//! Pictures, galleries, charts and grids of a page.
use super::Open;
use super::chart::{self, chart};
use super::picture::{self, Picture};
use super::state::{Did, State, Stop, range};
use super::view::{name, reveal, ring, soft};
use crate::home::text;
use crate::look::{Look, MONO};
use crate::panel::Panel;
use gpui_kit::{prelude::*, *};
use launcher_core::Line;
use launcher_core::page::{Body, ChartKind, Series, Tile};

/// The least width of a picture in a gallery, and the space between two.
const TILE: f32 = 116.;
const GAP: f32 = 10.;

/// How many pictures of a gallery are side by side.
pub fn across(width: f32) -> usize {
    ((width + GAP) / (TILE + GAP)).max(1.) as usize
}

pub fn shader_height(width: f32) -> f32 {
    (width * 0.625).min(360.)
}

impl Panel {
    pub(super) fn page_graphic(&self, open: &Open, c: usize, width: f32, look: &Look, cx: &mut Context<Self>) -> AnyElement {
        let card = &open.state.page.cards[c];
        let dim = |t: &'static str| div().text_color(look.dim).child(t).into_any_element();
        match &card.body {
            Body::Image(_) => match open.pictures.get(&card.id) {
                Some(Picture { image: Some(image), .. }) => {
                    let size = image.size(0);
                    let (w, h) = (size.width.0 as f32, size.height.0 as f32);
                    let fit = (width / w).min(420. / h).min(1.);
                    img(image.clone()).w(px(w * fit)).h(px(h * fit)).rounded(px(10.)).into_any_element()
                }
                Some(Picture { broken: true, .. }) => dim("This picture can't be shown."),
                _ => div().h(px(120.)).into_any_element(),
            },
            Body::Gallery { tiles, selected } => self.page_gallery(open, c, (tiles, *selected), width, look, cx).into_any_element(),
            Body::Chart { kind, series, labels, unit, selected } => {
                self.page_chart(open, c, (*kind, series, labels, unit, *selected), look, cx).into_any_element()
            }
            Body::Grid(lines) => self.page_grid(lines, width, look).into_any_element(),
            Body::Shader { .. } => {
                let shader = open.shaders.get(&card.id);
                let problem = shader
                    .and_then(|s| s.problem.as_ref())
                    .map(|p| div().mt(px(6.)).text_color(look.dim).child(launcher_core::sentence(p)));
                let image = shader.and_then(|s| s.image.clone()).map(|i| img(i).size_full().rounded(px(10.)));
                let nothing = problem.is_some() && image.is_none();
                let picture = div().w(px(width)).h(px(shader_height(width))).rounded(px(10.)).bg(soft(look)).children(image);
                div().children((!nothing).then_some(picture)).children(problem).into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    fn page_gallery(
        &self,
        open: &Open,
        c: usize,
        (tiles, selected): (&[Tile], Option<usize>),
        width: f32,
        look: &Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let (stop, card) = (Stop::Gallery(c), &open.state.page.cards[c].id);
        let focused = open.state.focus == Some(stop);
        let side = ((width + GAP) / across(width) as f32 - GAP).floor();
        let (w, h) = (side - 10., ((side - 10.) * 0.625).round());
        let all = tiles.iter().enumerate().map(|(i, tile)| {
            let on = selected == Some(i);
            let picture = open.pictures.get(&picture::tile(card, &tile.id));
            let image = picture.and_then(|p| p.image.clone()).map(|p| img(p).w(px(w)).h(px(h)).rounded(px(7.)));
            let title = div().px(px(2.)).flex().gap(px(6.)).child(div().flex_1().min_w_0().truncate().child(tile.title.clone()));
            let note =
                (!tile.note.is_empty()).then(|| div().flex_none().text_size(px(13.)).text_color(look.accent).child(tile.note.clone()));
            // One without a picture is a frame around its note. A grey area is a picture that is on its way.
            let empty = tile.picture.is_none() || picture.is_some_and(|p| p.broken);
            let frame = div().w(px(w)).h(px(h)).mb(px(5.)).rounded(px(7.)).overflow_hidden().flex().items_center().justify_center();
            let frame = if empty { frame.border_1().border_color(soft(look)) } else { frame.bg(soft(look)) };
            let (inside, beside) = if empty { (note, None) } else { (None, note) };
            let edge = match (on, focused) {
                (true, true) => look.accent,
                (true, false) => look.accent.opacity(0.5),
                _ => transparent_black(),
            };
            div()
                .id(SharedString::from(format!("{} {i}", name(stop))))
                .relative()
                .w(px(side))
                .p(px(3.))
                .rounded(px(10.))
                .border_2()
                .border_color(edge)
                .text_size(px(14.))
                .cursor_pointer()
                .child(frame.children(image).children(inside))
                .child(title.children(beside))
                .children((on && focused).then(|| reveal(open)))
                // The first click chooses, and one on what is chosen is Enter.
                .on_click(cx.listener(move |this, _, window, cx| {
                    let act = |s: &mut State| if on { s.activate(stop) } else { s.select(c, i) };
                    this.page_click(stop, act, window, cx)
                }))
        });
        let all: Vec<_> = all.collect();
        let ring = ring(open, stop, 10., look).filter(|_| selected.is_none());
        div().relative().flex().flex_wrap().gap(px(GAP)).children(all).children(ring)
    }

    /// Characters that all fit, as large as there is room for.
    fn page_grid(&self, lines: &[Line], width: f32, look: &Look) -> impl IntoElement + use<> {
        let columns = lines.iter().map(|l| l.0.iter().map(|s| s.text.chars().count()).sum::<usize>()).max().unwrap_or(0).max(1) as f32;
        let height = f32::from(self.room().height) - 190.;
        // A letter of the font is 0.6 wide and a line 1.2 high, so that frames made of characters close.
        let size = (width / columns / 0.602).min(height / lines.len().max(1) as f32 / 1.2).clamp(5., 32.);
        let lines = lines.iter().map(|l| div().whitespace_nowrap().child(text(l, look)));
        div().flex().justify_center().child(div().font_family(MONO).text_size(px(size)).line_height(relative(1.2)).children(lines))
    }

    #[allow(clippy::type_complexity)]
    fn page_chart(
        &self,
        open: &Open,
        c: usize,
        (kind, series, labels, unit, selected): (ChartKind, &[Series], &[String], &str, Option<usize>),
        look: &Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let (stop, dim) = (Stop::Chart(c), look.dim);
        let count = series.iter().map(|s| s.values.len()).max().unwrap_or(0);
        let amount = |v: f32| if unit.is_empty() { short(v) } else { format!("{} {unit}", short(v)) };
        let value = |s: &Series| selected.and_then(|i| *s.values.get(i)?).map(&amount);
        let strong = |t: String| div().font_family(MONO).text_color(look.fg).child(t);
        // Above it: which value is chosen, or how far the values reach.
        let (low, high) = range(kind, series.iter().flat_map(|s| s.values.iter().flatten().copied()));
        let names = series.iter().enumerate().filter(|_| series.len() > 1).map(|(n, s)| {
            let dot = div().size(px(8.)).flex_none().rounded(px(4.)).bg(chart::colour(n, look));
            div().flex().items_center().gap(px(6.)).child(dot).child(s.name.clone()).children(value(s).map(strong))
        });
        let chosen = selected.filter(|i| *i < count).map(|i| {
            let label = labels.get(i).filter(|_| labels.len() == count).cloned().unwrap_or_else(|| (i + 1).to_string());
            let one = series.first().filter(|_| series.len() == 1).map(|s| value(s).unwrap_or_else(|| "nothing".into()));
            div().flex().gap(px(8.)).child(label).children(one.map(strong))
        });
        let above = div().flex().flex_wrap().gap(px(14.)).mb(px(6.)).text_size(px(13.)).text_color(dim).children(chosen).children(names);
        let above = above.child(div().ml_auto().child(format!("{} to {}", short(low), amount(high))));
        let select = move |state: &mut State, x: f32| state.select(c, (x * count as f32) as usize);
        let area = div().relative().child(chart(kind, series, selected, look)).children(ring(open, stop, 4., look));
        div()
            .child(above)
            .child(area.child(self.page_pointer(stop, select, cx)))
            .when(!labels.is_empty(), |d| d.child(div().mt(px(4.)).text_size(px(13.)).text_color(dim).child(chart::names(labels, count))))
    }

    /// Follows the pressed pointer over a chart or slider. `act` gets the place from 0 to 1.
    pub(super) fn page_pointer(&self, stop: Stop, act: impl Fn(&mut State, f32) -> Did + 'static, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.weak_entity();
        let to = move |x: Pixels, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let part = ((x - bounds.left()) / bounds.size.width).clamp(0., 0.9999);
            let _ = me.update(cx, |this, cx| this.page_click(stop, |s| act(s, part), window, cx));
        };
        let (to, me) = (std::rc::Rc::new(to), cx.weak_entity());
        let area = |bounds, window: &mut Window, _: &mut App| window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let listen = move |bounds: Bounds<Pixels>, hitbox: Hitbox, window: &mut Window, _: &mut App| {
            let (press, holder) = (to.clone(), me.clone());
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && hitbox.is_hovered(window) {
                    let _ = holder.update(cx, |this, _| this.page.iter_mut().for_each(|o| o.drag = Some(stop)));
                    press(e.position.x, bounds, window, cx);
                }
            });
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                let dragged = me.upgrade().is_some_and(|p| p.read(cx).page.as_ref().is_some_and(|o| o.drag == Some(stop)));
                if phase != DispatchPhase::Bubble || !dragged {
                    return;
                }
                if e.pressed_button == Some(MouseButton::Left) {
                    to(e.position.x, bounds, window, cx);
                } else {
                    let _ = me.update(cx, |this, _| this.page.iter_mut().for_each(|o| o.drag = None));
                }
            });
        };
        canvas(area, listen).absolute().inset_0().cursor_pointer().into_any_element()
    }
}

/// Without digits that say nothing: 0.30000001 is 0.3, and 1234.5678 is 1234.57.
pub fn short(v: f32) -> String {
    format!("{v:.2}").trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::{across, short};

    #[test]
    fn numbers_for_people() {
        assert_eq!([0.3, 1234.5678, 20., -0.5, 0.].map(short), ["0.3", "1234.57", "20", "-0.5", "0"]);
        assert_eq!([100., 241., 242., 802.].map(across), [1, 1, 2, 6]);
    }
}
