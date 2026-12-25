//! Characters in a grid: games, clocks, big text. Painted without an element for each line, because a game sends thirty of them a second.
use super::state::{Did, State};
use crate::look::{Look, mono, zoom};
use crate::panel::Panel;
use gpui_kit::{prelude::*, *};
use launcher_core::Line;
use launcher_core::page::{Body, PageEvent};

/// The least and the largest size of its letters, on a page among others and on one that is only this grid.
const SIZES: (f32, f32) = (5., 32.);
const LARGE: f32 = 120.;

/// The lines, ready for the text system.
struct Cells {
    lines: Vec<(SharedString, Vec<TextRun>)>,
    columns: usize,
}

/// How large a letter and its cell are.
#[derive(Clone, Copy)]
struct Fit {
    font: Pixels,
    cell: Size<Pixels>,
}

impl Cells {
    fn new(lines: &[Line], look: &Look) -> Cells {
        let mut columns = 1;
        let one = |line: &Line| {
            let (mut text, mut runs, mut wide) = (String::new(), vec![], 0);
            for span in &line.0 {
                let start = text.len();
                for c in span.text.chars() {
                    text.push(c);
                    wide += 1;
                    if two(c) {
                        text.push(' '); // Its second cell.
                        wide += 1;
                    }
                }
                let weight = if span.bold { FontWeight::MEDIUM } else { FontWeight::NORMAL };
                runs.push(TextRun {
                    len: text.len() - start,
                    font: Font { weight, ..font(mono()) },
                    color: look.tone(span.tone),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            columns = columns.max(wide);
            (text.into(), runs)
        };
        let lines = lines.iter().map(one).collect();
        Cells { lines, columns }
    }

    /// As large as there is room for. A cell is whole pixels of the screen, so that frames made of characters close and nothing trembles.
    fn fit(&self, room: Size<Pixels>, (least, most): (f32, f32), window: &Window) -> Fit {
        let system = window.text_system();
        let id = system.resolve_font(&font(mono()));
        let sample = px(100.);
        let part = |v: Pixels| f32::from(v) / 100.;
        // Of a font that has neither: the usual proportions.
        let wide = system.ch_advance(id, sample).map(part).ok().filter(|w| *w > 0.1).unwrap_or(0.6);
        let high = Some(part(system.ascent(id, sample)) + part(system.descent(id, sample)).abs()).filter(|h| *h > 0.5).unwrap_or(1.2);
        let scale = window.scale_factor();
        let (across, down) = (f32::from(room.width) / self.columns as f32, f32::from(room.height) / self.lines.len().max(1) as f32);
        let whole = |v: f32| (v * scale + 0.01).floor().max(1.) / scale;
        let width = whole((across.min(down / high * wide)).clamp(least * wide, most * wide));
        Fit { font: px(width / wide), cell: size(px(width), px(whole(width / wide * high))) }
    }

    fn paint(self, at: Point<Pixels>, fit: Fit, window: &mut Window, cx: &mut App) {
        for (row, (text, runs)) in self.lines.into_iter().enumerate() {
            if !text.is_empty() {
                let line = window.text_system().shape_line(text, fit.font, &runs, Some(fit.cell.width));
                let at = point(at.x, at.y + fit.cell.height * row as f32);
                let _ = line.paint(at, fit.cell.height, TextAlign::Left, None, window, cx);
            }
        }
    }
}

/// Characters that take two cells in every terminal: those of Chinese, Japanese and Korean, and emoji.
fn two(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{115f}' | '\u{2e80}'..='\u{303e}' | '\u{3041}'..='\u{a4cf}' | '\u{ac00}'..='\u{d7a3}' | '\u{f900}'..='\u{faff}'
        | '\u{fe30}'..='\u{fe6f}' | '\u{ff00}'..='\u{ff60}' | '\u{ffe0}'..='\u{ffe6}' | '\u{1f300}'..='\u{1f64f}' | '\u{1f680}'..='\u{1f6ff}'
        | '\u{1f900}'..='\u{1faff}' | '\u{20000}'..='\u{3fffd}')
}

/// The grid of a page that is nothing else, and gets every key: it has all the room there is.
pub fn alone(state: &State) -> Option<&[Line]> {
    match state.page.cards.as_slice() {
        [card] if state.takes_all() => match &card.body {
            Body::Grid(lines) => Some(lines),
            _ => None,
        },
        _ => None,
    }
}

impl Panel {
    /// A grid among other cards: as wide as the card, and no higher than the page.
    pub(super) fn page_grid(&self, lines: &[Line], width: f32, look: &Look, window: &Window) -> Div {
        let cells = Cells::new(lines, look);
        let fit = cells.fit(size(px(width * zoom()), self.room().height - px(190. * zoom())), SIZES, window);
        let (w, h) = (fit.cell.width * cells.columns as f32, fit.cell.height * cells.lines.len() as f32);
        let grid = canvas(|_, _, _| {}, move |bounds, _, window, cx| cells.paint(bounds.origin, fit, window, cx));
        div().flex().justify_center().child(grid.w(w).h(h))
    }

    /// A grid that is the whole page. A click on it is `Select` with the number of the cell, counted along the lines, each as long as the longest.
    pub(super) fn page_screen(&self, lines: &[Line], card: &str, look: &Look, cx: &mut Context<Self>) -> Div {
        let (cells, me, card) = (Cells::new(lines, look), cx.weak_entity(), card.to_string());
        let place = move |room: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            let fit = cells.fit(room.size, (SIZES.0, LARGE), window);
            let all = size(fit.cell.width * cells.columns as f32, fit.cell.height * cells.lines.len() as f32);
            let corner = room.origin + point((room.size.width - all.width) / 2., (room.size.height - all.height) / 2.);
            // On a whole pixel too.
            let corner = corner.map(|v| px((f32::from(v) * window.scale_factor()).round() / window.scale_factor()));
            let area = window.insert_hitbox(Bounds::new(corner, all), HitboxBehavior::Normal);
            (cells, fit, area)
        };
        let paint = move |_: Bounds<Pixels>, (cells, fit, area): (Cells, Fit, Hitbox), window: &mut Window, cx: &mut App| {
            let (at, columns, rows) = (area.bounds.origin, cells.columns, cells.lines.len());
            cells.paint(at, fit, window, cx);
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && area.is_hovered(window) {
                    let number = |v: Pixels, cell: Pixels, most: usize| ((v / cell).max(0.) as usize).min(most.saturating_sub(1));
                    let (x, y) = (number(e.position.x - at.x, fit.cell.width, columns), number(e.position.y - at.y, fit.cell.height, rows));
                    let event = PageEvent::Select { card: card.clone(), index: y * columns + x };
                    let _ = me.update(cx, |this, cx| this.page_did(Did::Send(event), window, cx));
                }
            });
        };
        div().flex_1().min_h_0().overflow_hidden().p(px(6. * zoom())).child(canvas(place, paint).size_full())
    }
}

#[cfg(test)]
mod tests {
    use super::{Cells, two};
    use crate::look::Look;
    use launcher_core::{Line, Span, Tone};

    #[test]
    fn wide_characters_take_two_cells() {
        assert_eq!(["日", "é", "█", "🎈", "⣿", "│"].map(|c| two(c.chars().next().unwrap())), [true, false, false, true, false, false]);
        let span = |text: &str, bold| Span { text: text.into(), tone: Tone::Good, bold };
        let cells = Cells::new(&[Line(vec![span("a日", false), span("b", true)]), Line(vec![])], &Look::default());
        assert_eq!((cells.lines[0].0.as_str(), cells.columns, cells.lines.len()), ("a日 b", 4, 2));
        assert_eq!(cells.lines[0].1.iter().map(|r| r.len).collect::<Vec<_>>(), [5, 1]);
    }
}
