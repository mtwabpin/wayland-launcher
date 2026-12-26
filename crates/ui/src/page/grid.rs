//! Characters in a grid: games, clocks, big text. Painted without an element for each line, because a game sends thirty of them a second.
//! And each character by itself: there are few different ones, while a whole line is another one each time, and that takes long.
mod boxes;

use super::state::{Did, State};
use crate::look::{Look, mono, zoom};
use crate::panel::Panel;
use boxes::Shape;
use gpui_kit::{prelude::*, *};
use launcher_core::Line;
use launcher_core::page::{Body, PageEvent};
use std::cell::Cell;
use std::collections::{HashMap, hash_map::Entry};
use std::time::{Duration, Instant};

/// The least and the largest size of its letters, on a page among others and on one that is only this grid.
const SIZES: (f32, f32) = (5., 32.);
const LARGE: f32 = 120.;
/// How thick a line made of characters is, as part of the size of the letters.
const THIN: f32 = 0.07;
/// With more different characters than this, those that aren't in the last picture any more are forgotten.
const MOST: usize = 4096;
/// Finding the glyphs of characters that haven't been there yet may take about this long in one picture, and one part of so many of the time over all. A
/// Chinese one takes a tenth of a millisecond, one that few fonts have more, and a page may send others all the time. What has to wait comes later.
const AT_ONCE: Duration = Duration::from_millis(8);
const PARTS: u32 = 4;
/// At least so long until the picture with what had to wait.
const NEXT: Duration = Duration::from_millis(30);

/// What is in the cells.
struct Cells {
    signs: Vec<Sign>,
    whole: Vec<Whole>,
    columns: usize,
    rows: usize,
}

/// A line in which characters belong together, as in Arabic or in a flag: it goes to the text system as a whole.
struct Whole {
    row: u32,
    text: SharedString,
    runs: Vec<TextRun>,
    /// Lines and blocks in it, and where the text has a space for each. Only the text system knows the cell of that one.
    boxes: Vec<(usize, Sign)>,
}

/// One character that isn't a space, in a cell.
#[derive(Debug, PartialEq)]
struct Sign {
    row: u32,
    column: u32,
    c: char,
    bold: bool,
    color: Hsla,
}

/// The glyphs of the characters that a grid has had until now, in one size. GPUI keeps it with the elements, so it goes when the grid does.
#[derive(Default)]
struct Glyphs {
    /// They are for this font, and as `letters` knew the others then.
    font: (SharedString, u32),
    /// With the number of the last picture that had it.
    known: HashMap<(char, bool), (u32, Vec<Glyph>)>,
    picture: u32,
    /// Another picture is on its way, for characters that weren't in this one.
    more: bool,
}

thread_local! {
    /// When all the time that new characters have taken, in all grids together, has been waited for.
    static EVEN: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// So long until the next new character may come.
fn wait(even: Option<Instant>, now: Instant) -> Duration {
    even.map_or(Duration::ZERO, |even| even.saturating_duration_since(now + AT_ONCE * PARTS))
}

fn spent(even: Option<Instant>, began: Instant, took: Duration) -> Instant {
    even.map_or(began, |even| even.max(began)) + took * PARTS
}

/// Where it lies from the left end of the base line.
struct Glyph {
    font: FontId,
    id: GlyphId,
    at: Point<Pixels>,
    colored: bool,
}

fn letters(bold: bool) -> Font {
    Font { weight: if bold { FontWeight::MEDIUM } else { FontWeight::NORMAL }, ..font(mono()) }
}

impl Glyphs {
    fn begin(&mut self) {
        let font = (mono(), crate::letters::turn());
        if self.font != font {
            (self.font, self.known) = (font, HashMap::new());
        }
        if self.known.len() > MOST {
            self.known.retain(|_, (last, _)| *last == self.picture);
        }
        self.picture = self.picture.wrapping_add(1);
    }

    /// None when there is no time for it now. The first time also when that began, because painting it takes longer then too.
    fn of(&mut self, c: char, bold: bool, size: Pixels, window: &Window) -> Option<(&[Glyph], Option<Instant>)> {
        let mut first = None;
        let known = match self.known.entry((c, bold)) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(new) => {
                let began = Instant::now();
                // There are few of these, and they are quick. So a screen of letters is there at once.
                if !wait(EVEN.get(), began).is_zero() && !c.is_ascii() {
                    return None;
                }
                let run = TextRun {
                    len: c.len_utf8(),
                    font: letters(bold),
                    color: Hsla::default(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window.text_system().layout_line(c.to_string(), size, &[run], None);
                let glyphs = line.runs.iter().flat_map(|run| run.glyphs.iter().map(|g| (run.font_id, g)));
                let glyphs = glyphs.map(|(font, g)| Glyph { font, id: g.id, at: g.position, colored: g.is_emoji }).collect();
                first = Some(began);
                new.insert((0, glyphs))
            }
        };
        known.0 = self.picture;
        Some((&known.1, first))
    }
}

/// How large a letter and its cell are.
#[derive(Clone, Copy)]
struct Fit {
    font: Pixels,
    cell: Size<Pixels>,
}

impl Cells {
    fn new(lines: &[Line], look: &Look) -> Cells {
        let mut cells = Cells { signs: vec![], whole: vec![], columns: 1, rows: lines.len() };
        for (row, line) in (0..).zip(lines) {
            let whole = line.0.iter().any(|span| span.text.chars().any(|c| !single(c)));
            let (mut text, mut runs, mut boxes, mut column) = (String::new(), vec![], vec![], 0);
            for span in &line.0 {
                let (start, color) = (text.len(), look.tone(span.tone));
                for c in span.text.chars() {
                    let sign = Sign { row, column, c, bold: span.bold, color };
                    column += 1 + two(c) as u32;
                    if !whole {
                        cells.signs.extend((c != ' ').then_some(sign));
                    } else if boxes::is_box(c) {
                        boxes.push((text.len(), sign));
                        text.push(' ');
                    } else {
                        text.push(c);
                        text.extend(two(c).then_some(' ')); // Its second cell.
                    }
                }
                runs.push(TextRun {
                    len: text.len() - start,
                    font: letters(span.bold),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            cells.columns = cells.columns.max(column as usize);
            if whole {
                cells.whole.push(Whole { row, text: text.into(), runs, boxes });
            }
        }
        cells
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
        let (across, down) = (f32::from(room.width) / self.columns as f32, f32::from(room.height) / self.rows.max(1) as f32);
        let whole = |v: f32| (v * scale + 0.01).floor().max(1.) / scale;
        let width = whole((across.min(down / high * wide)).clamp(least * wide, most * wide));
        Fit { font: px(width / wide), cell: size(px(width), px(whole(width / wide * high))) }
    }

    fn paint(self, at: Point<Pixels>, fit: Fit, window: &mut Window, cx: &mut App) {
        let at = at.map(|v| px((f32::from(v) * window.scale_factor()).round() / window.scale_factor()));
        for Whole { row, text, runs, boxes } in self.whole {
            let line = window.text_system().shape_line(text, fit.font, &runs, Some(fit.cell.width));
            // One that is read from the right begins on the left of its place.
            let first = line.runs.iter().flat_map(|run| run.glyphs.iter()).fold(px(0.), |x, g| x.min(g.position.x));
            let at = point(at.x - first, at.y + fit.cell.height * row as f32);
            let _ = line.paint(at, fit.cell.height, TextAlign::Left, None, window, cx);
            for g in line.runs.iter().flat_map(|run| run.glyphs.iter()) {
                if let Ok(i) = boxes.binary_search_by_key(&g.index, |b| b.0) {
                    let left = fit.cell.width * (g.position.x / fit.cell.width).round();
                    paint_box(&boxes[i].1, Bounds::new(at + point(left, px(0.)), fit.cell), fit.font, window);
                }
            }
        }
        let system = window.text_system();
        let id = system.resolve_font(&letters(false));
        let (up, down) = (system.ascent(id, fit.font), system.descent(id, fit.font).abs());
        let base = (fit.cell.height - up - down) / 2. + up;
        let all = size(fit.cell.width * self.columns as f32, fit.cell.height * self.rows as f32);
        let glyphs = window.use_keyed_state(("glyphs", f32::from(fit.font).to_bits()), cx, |_, _| Glyphs::default());
        // One layer: nothing in it lies over anything else, so GPUI doesn't have to find out what does.
        window.paint_layer(Bounds::new(at, all), |window| {
            glyphs.update(cx, |glyphs, cx| {
                glyphs.begin();
                let mut all = true;
                for sign in &self.signs {
                    let cell = at + point(fit.cell.width * sign.column as f32, fit.cell.height * sign.row as f32);
                    if boxes::is_box(sign.c) {
                        paint_box(sign, Bounds::new(cell, fit.cell), fit.font, window);
                        continue;
                    }
                    let Some((known, first)) = glyphs.of(sign.c, sign.bold, fit.font, window) else {
                        all = false;
                        continue;
                    };
                    for g in known {
                        let at = cell + point(g.at.x, base + g.at.y);
                        let _ = match g.colored {
                            true => window.paint_emoji(at, g.font, g.id, fit.font),
                            false => window.paint_glyph(at, g.font, g.id, fit.font, sign.color),
                        };
                    }
                    if let Some(began) = first {
                        EVEN.set(Some(spent(EVEN.get(), began, began.elapsed())));
                    }
                }
                if !all && !std::mem::replace(&mut glyphs.more, true) {
                    let (view, next) = (window.current_view(), wait(EVEN.get(), Instant::now()).max(NEXT));
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(next).await;
                        let _ = this.update(cx, |glyphs, cx| {
                            glyphs.more = false;
                            App::notify(cx, view);
                        });
                    })
                    .detach();
                }
            })
        });
    }
}

/// Lines and blocks, which touch those in the next cells and no more.
fn paint_box(sign: &Sign, cell: Bounds<Pixels>, font: Pixels, window: &mut Window) {
    let scale = window.scale_factor();
    let whole = |v: Pixels| (f32::from(v) * scale).round() as i32;
    let real = |v: i32| px(v as f32 / scale);
    let (w, h) = (whole(cell.size.width), whole(cell.size.height));
    let Some(shape) = boxes::shape(sign.c, (w, h), whole(font * THIN)) else { return };
    match shape {
        Shape::Rects(rects) => {
            for [left, top, right, bottom] in rects {
                let rect = Bounds::from_corners(cell.origin + point(real(left), real(top)), cell.origin + point(real(right), real(bottom)));
                window.paint_quad(fill(rect, sign.color));
            }
        }
        Shape::Shade(part) => window.paint_quad(fill(cell, sign.color.opacity(part))),
        // The corner of a frame that is larger than the cell, and cut off at its edge.
        Shape::Corner { right, down, at: (x, y), thick } => {
            let (from, to) = (
                if right { (x, x + 2 * w) } else { (x + thick - 2 * w, x + thick) },
                if down { (y, y + 2 * h) } else { (y + thick - 2 * h, y + thick) },
            );
            let frame = Bounds::from_corners(cell.origin + point(real(from.0), real(to.0)), cell.origin + point(real(from.1), real(to.1)));
            let round = real((w / 2).min(h / 2));
            window.with_content_mask(Some(ContentMask { bounds: cell }), |window| {
                window.paint_quad(quad(frame, round, transparent_black(), real(thick), sign.color, BorderStyle::Solid));
            });
        }
        Shape::Slanted { up, down, thick } => {
            window.with_content_mask(Some(ContentMask { bounds: cell }), |window| {
                for (from, to) in [(up, (cell.bottom_left(), cell.top_right())), (down, (cell.origin, cell.bottom_right()))]
                    .into_iter()
                    .filter(|l| l.0)
                    .map(|l| l.1)
                {
                    let mut line = PathBuilder::stroke(real(thick));
                    line.move_to(from);
                    line.line_to(to);
                    if let Ok(line) = line.build() {
                        window.paint_path(line, sign.color);
                    }
                }
            });
        }
    }
}

/// Whether a character has its glyph for itself, wherever it stands: letters of Latin, Greek and Cyrillic, signs, Chinese, Japanese, Korean
/// and most emoji. Not what joins the one before it, as an accent does.
fn single(c: char) -> bool {
    matches!(c, '\u{20}'..='\u{7e}' | '\u{a0}'..='\u{2ff}' | '\u{370}'..='\u{482}' | '\u{48a}'..='\u{58f}' | '\u{1e00}'..='\u{200a}'
        | '\u{2010}'..='\u{2027}' | '\u{202f}'..='\u{205f}' | '\u{2070}'..='\u{20cf}' | '\u{2100}'..='\u{2bff}'
        | '\u{2e80}'..='\u{3029}' | '\u{3030}'..='\u{3098}' | '\u{309b}'..='\u{a4cf}' | '\u{ac00}'..='\u{d7a3}'
        | '\u{f900}'..='\u{faff}' | '\u{fe30}'..='\u{fe6f}' | '\u{ff01}'..='\u{ff9d}' | '\u{ffa1}'..='\u{ffee}'
        | '\u{1f000}'..='\u{1f1e5}' | '\u{1f200}'..='\u{1f3fa}' | '\u{1f400}'..='\u{1faff}' | '\u{20000}'..='\u{3fffd}')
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
        let (w, h) = (fit.cell.width * cells.columns as f32, fit.cell.height * cells.rows as f32);
        let grid = canvas(|_, _, _| {}, move |bounds, _, window, cx| cells.paint(bounds.origin, fit, window, cx));
        div().flex().justify_center().child(grid.w(w).h(h))
    }

    /// A grid that is the whole page. A click on it is `Select` with the number of the cell, counted along the lines, each as long as the longest.
    pub(super) fn page_screen(&self, lines: &[Line], card: &str, look: &Look, cx: &mut Context<Self>) -> Div {
        let (cells, me, card) = (Cells::new(lines, look), cx.weak_entity(), card.to_string());
        let place = move |room: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            let fit = cells.fit(room.size, (SIZES.0, LARGE), window);
            let all = size(fit.cell.width * cells.columns as f32, fit.cell.height * cells.rows as f32);
            let corner = room.origin + point((room.size.width - all.width) / 2., (room.size.height - all.height) / 2.);
            // On a whole pixel too.
            let corner = corner.map(|v| px((f32::from(v) * window.scale_factor()).round() / window.scale_factor()));
            let area = window.insert_hitbox(Bounds::new(corner, all), HitboxBehavior::Normal);
            (cells, fit, area)
        };
        let paint = move |_: Bounds<Pixels>, (cells, fit, area): (Cells, Fit, Hitbox), window: &mut Window, cx: &mut App| {
            let (at, columns, rows) = (area.bounds.origin, cells.columns, cells.rows);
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
    use super::{AT_ONCE, Cells, PARTS, spent, two, wait};
    use crate::look::Look;
    use launcher_core::{Line, Span, Tone};
    use std::time::{Duration, Instant};

    #[test]
    fn new_characters_get_their_part_of_the_time() {
        let began = Instant::now();
        // Pictures with 2000 new characters each, for a minute. The clock goes on a little between two of them, also when nothing is done.
        for one in [Duration::from_micros(100), Duration::from_millis(200)] {
            let (mut even, mut now, mut taken) = (None, began, Duration::ZERO);
            while now - began < Duration::from_secs(60) {
                let picture = now;
                for _ in 0..2000 {
                    now += Duration::from_nanos(50);
                    if wait(even, now).is_zero() {
                        even = Some(spent(even, now, one));
                        (now, taken) = (now + one, taken + one);
                    }
                }
                assert!(now - picture <= AT_ONCE * 2 + one, "{:?} in one picture, {one:?} for each", now - picture);
                now += Duration::from_millis(30);
            }
            assert!(taken < (now - began) / PARTS + AT_ONCE * 2 + one, "{taken:?} in a minute, {one:?} for each");
            assert!(taken > (now - began) / PARTS / 2, "and it gets on: {taken:?}, {one:?} for each");
        }
    }

    fn span(text: &str, bold: bool) -> Span {
        Span { text: text.into(), tone: Tone::Good, bold }
    }

    #[test]
    fn wide_characters_take_two_cells() {
        assert_eq!(["日", "é", "█", "🎈", "⣿", "│"].map(|c| two(c.chars().next().unwrap())), [true, false, false, true, false, false]);
        let cells =
            Cells::new(&[Line(vec![span("a日", false), span(" b", true)]), Line(vec![]), Line(vec![span("ｱ", false)])], &Look::default());
        let signs: Vec<_> = cells.signs.iter().map(|s| (s.row, s.column, s.c, s.bold)).collect();
        assert_eq!(signs, [(0, 0, 'a', false), (0, 1, '日', false), (0, 4, 'b', true), (2, 0, 'ｱ', false)]);
        assert_eq!((cells.columns, cells.rows, cells.whole.len()), (5, 3, 0));
    }

    #[test]
    fn what_belongs_together_stays_in_one_line() {
        // An accent of its own, Arabic, Hindi, a flag, an emoji of two characters.
        for text in ["e\u{301}█│", "سلام█│", "नमस्ते█│", "🇫🇷█│", "❤\u{fe0f}█│"] {
            let cells = Cells::new(&[Line::plain("abc"), Line(vec![span("日", true), span(text, false)])], &Look::default());
            assert_eq!(cells.signs.iter().map(|s| (s.row, s.c)).collect::<Vec<_>>(), [(0, 'a'), (0, 'b'), (0, 'c')], "{text}");
            let [whole] = cells.whole.as_slice() else { panic!("{text}") };
            assert_eq!((whole.row, whole.text.as_str()), (1, format!("日 {}", text.replace(['█', '│'], " ")).as_str()));
            assert_eq!(whole.runs.iter().map(|r| r.len).collect::<Vec<_>>(), [4, whole.text.len() - 4]);
            let end = whole.text.len();
            assert_eq!(whole.boxes.iter().map(|(at, s)| (*at, s.c)).collect::<Vec<_>>(), [(end - 2, '█'), (end - 1, '│')], "{text}");
        }
    }
}
