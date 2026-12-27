//! What is below an empty prompt, as far as the settings want it: apps, then the log.
use crate::icons::Room;
use crate::log::{Part, Row};
use crate::look::{Look, icon, mono, px, zoom};
use crate::panel::{Panel, author};
use gpui_kit::{prelude::*, *};
use launcher_core::find::Filter;
use launcher_core::{Block, EntryId, Item, Line, Source, State, Tone};
use std::time::SystemTime;

/// Longer lines are cut on screen. The store keeps them whole, and so does copying.
const MAX_LINE: usize = 20_000;

impl Panel {
    /// Nothing is between the prompt and the first entry of the log.
    fn begins_with_log(&self) -> bool {
        self.found().is_none() && !self.folded() && self.apps().is_empty() && !self.status.any()
    }

    /// Nothing is between the prompt and the last line, not even space.
    pub fn home_empty(&self) -> bool {
        self.begins_with_log() && self.listed().entries.is_empty() && !self.says_empty()
    }

    /// The log is empty, and somebody who is new shall hear what it is for.
    fn says_empty(&self) -> bool {
        self.engine.config().window.hints && self.log.entries.is_empty()
    }

    pub fn home(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // Rows with a width of their own: the list also measures them without one, and wrapped text would count as one line.
        let width = self.width() - gpui_kit::px(2.);
        let rows = cx.processor(move |this: &mut Self, row, window, cx| div().w(width).child(this.row(row, window, cx)).into_any_element());
        let me = cx.weak_entity();
        let after = canvas(
            move |_, _, cx| {
                let _ = me.update(cx, |this, cx| {
                    this.trouble_drawn(cx);
                    if this.listed_mut().keep_up() {
                        let me = cx.weak_entity();
                        cx.defer(move |cx| drop(me.update(cx, |_, cx| cx.notify())));
                    }
                });
            },
            |_, _, _, _| {},
        );
        div()
            .flex()
            .flex_col()
            .flex_shrink(1.)
            .min_h_0()
            .w_full()
            .child(
                list(self.listed().list.clone(), rows).with_sizing_behavior(ListSizingBehavior::Infer).flex_shrink(1.).min_h_0().w_full(),
            )
            .child(after.absolute().size_0())
    }

    fn row(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let look = Look::of(cx);
        match self.listed().row(row) {
            Row::Pins if self.found().is_some() => div().h(px(8.)).into_any_element(),
            Row::Pins if self.folded() => self.fold_line(&look, cx).into_any_element(),
            Row::Empty if self.folded() && self.found().is_none() => div().into_any_element(),
            Row::Pins if self.begins_with_log() => div().into_any_element(),
            Row::Pins => self.pinned(&look, window, cx),
            Row::Empty => match self.search_silence() {
                Some(text) => div().px(px(18.)).pb(px(18.)).text_color(look.dim).child(text).into_any_element(),
                None if self.says_empty() => self.empty(&look, cx),
                None => div().into_any_element(),
            },
            Row::Head(e) => self.head(e, &look, cx),
            Row::Body(e, part) => self.body(e, part, &look, window, cx),
        }
    }

    fn pinned(&mut self, look: &Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let pins = self.apps().to_vec();
        let button = |(i, item): (usize, &Item)| {
            let (own, other) = (item.clone(), item.clone());
            div()
                .id(("pin", i))
                .role(Role::Button)
                .aria_label(item.title.clone())
                .aria_selected(self.pin == Some(i))
                .flex_none()
                .w(px(76.))
                .py(px(8.))
                .px(px(2.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .rounded(px(12.))
                .border_2()
                .border_color(if self.pin == Some(i) { look.accent } else { transparent_black() })
                .cursor_pointer()
                .when(self.pointing(), |b| b.hover(|b| b.bg(look.hover)))
                .child(self.tile(item, 42., 11., look.surface, window, cx))
                .child(div().w_full().truncate().text_center().text_size(px(13.)).child(item.title.clone()))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, _, cx| {
                        this.open_menu(other.clone(), cx);
                    }),
                )
                .on_click(cx.listener(move |this, _, window, cx| this.activate(own.clone(), 0, window, cx)))
        };
        let buttons: Vec<_> = pins.iter().enumerate().map(button).collect();
        let row = div().flex().gap(px(6.)).px(px(18.)).pt(px(if pins.is_empty() { 10. } else { 14. }));
        let row = row.when(!pins.is_empty(), |r| r.pb(px(12.))).children(buttons);
        div().child(row).children(self.status_lines(look, cx)).into_any_element()
    }

    fn head(&self, at: usize, look: &Look, cx: &mut Context<Self>) -> AnyElement {
        let e = &self.listed().entries[at];
        let (id, input, fg) = (e.id, e.input.clone(), look.fg);
        // A text of strangers, a notification: who it is from stands in place of the line, and nothing of it goes into the prompt, where it would be
        // one Enter away from running.
        let app = if let Source::App { name, .. } = &e.source { Some(name.clone()) } else { None };
        let (typed, title) = (app.is_none(), app.unwrap_or_else(|| e.input.clone()));
        let sign = match typed {
            true => div().text_color(look.accent).child("›"),
            false => div().h(px(21.)).flex().items_center().child(svg().path(icon("bell")).size(px(14.)).text_color(look.dim)),
        };
        let chosen = self.entry.is_some_and(|(i, _)| i == id);
        let note = match e.state {
            State::Running => Some("running"),
            State::Stopped => Some("stopped"),
            _ => None,
        };
        let copy = div()
            .id("copy")
            .role(Role::Button)
            .aria_label("Copy")
            .when(!chosen, |c| c.invisible())
            .when(!chosen && self.pointing(), |c| c.group_hover("entry", |c| c.visible()))
            .cursor_pointer()
            .h(px(21.))
            .flex()
            .items_center()
            .child(svg().path(icon(if self.copied == Some(id) { "check" } else { "copy" })).size(px(16.)).text_color(look.dim))
            .on_click(cx.listener(move |this, _, _, cx| this.copy_entry(id, cx)));
        let line = div()
            .id(("head", id as u64))
            .group("entry")
            .flex()
            .items_start()
            .gap(px(10.))
            .mx(px(-10.))
            .px(px(10.))
            .py(px(4.))
            .rounded(px(10.))
            .when(chosen, |l| l.bg(look.surface))
            .font_family(mono())
            .text_size(px(14.))
            .line_height(px(21.))
            .text_color(look.dim)
            .child(sign)
            .child(
                div()
                    .id("again")
                    .aria_label(title.clone())
                    .flex_1()
                    .min_w_0()
                    .line_clamp(5)
                    .text_ellipsis()
                    .when(chosen, |t| t.text_color(fg))
                    .child(marked(&Line::plain(&title), self.found().map(|s| &*s.filter), look))
                    .when(typed, |t| {
                        t.role(Role::Button)
                            .aria_description(note.unwrap_or("Use it again"))
                            .cursor_pointer()
                            .when(self.pointing(), |t| t.hover(move |t| t.text_color(fg)))
                            .on_click(cx.listener(move |this, _, window, cx| this.fill(&input, window, cx)))
                    }),
            )
            .child(copy)
            .children(author(&e.source).filter(|_| typed))
            .children(note)
            .child(time(e.at));
        // The line keeps its place, whether it is chosen or not. The first one has that of the prompt above it.
        let first = at == 0 && self.begins_with_log();
        let line = div()
            .when(!first, |l| l.border_t_1().border_color(look.hover))
            .pt(px(8.))
            .when(e.blocks.iter().all(empty), |l| l.pb(px(8.)))
            .child(line);
        self.end(at, e.blocks.iter().all(empty), div().px(px(18.)).child(line))
    }

    /// Room below the very last row.
    fn end(&self, entry: usize, last: bool, row: Div) -> AnyElement {
        row.when(last && entry + 1 == self.listed().entries.len(), |r| r.pb(px(18.))).into_any_element()
    }

    fn body(&mut self, at: usize, part: Part, look: &Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let found = self.found().map(|s| s.filter.clone());
        let found = found.as_deref();
        let e = &self.listed().entries[at];
        let block = &e.blocks[part.block];
        let row = div().px(px(18.)).pl(px(36.)).when(part.last, |r| r.pb(px(12.)));
        let code = |r: Div| r.font_family(mono()).text_size(px(14.)).line_height(px(21.));
        let row = match block {
            Block::Text(lines) => row.child(marked(&lines[part.at], found, look)),
            Block::Output(lines) => code(row).child(marked(&lines[part.at], found, look)),
            Block::Big(big) => row.child(div().font_family(mono()).text_size(px(26.)).line_height(relative(1.2)).child(big.clone())),
            Block::Progress { value, label } => row.child(label.clone()).child(
                div().mt(px(6.)).mb(px(4.)).h(px(8.)).max_w(px(360.)).rounded(px(4.)).bg(look.surface).child(
                    div().h_full().w(relative(if value.is_finite() { value.clamp(0., 1.) } else { 0. })).rounded(px(4.)).bg(look.accent),
                ),
            ),
            Block::Table { head, rows } => {
                let is_head = !head.is_empty() && part.at == 0;
                let cells = if is_head { head } else { &rows[part.at - !head.is_empty() as usize] };
                let wide = |column: usize| {
                    let some = std::iter::once(head).chain(rows.iter().take(50)).filter_map(|r| r.get(column));
                    some.map(|c| c.chars().count()).max().unwrap_or(0).clamp(3, 40) as f32
                };
                let cells = cells
                    .iter()
                    .enumerate()
                    .map(|(i, c)| div().flex_grow(wide(i)).flex_shrink(1.).flex_basis(px(0.)).min_w_0().truncate().child(c.clone()));
                row.child(div().flex().gap(px(16.)).py(px(2.)).text_size(px(14.)).children(cells).when(is_head, |r| r.text_color(look.dim)))
            }
            Block::List(items) => {
                let (item, look) = (items[part.at].clone(), *look);
                let own = item.clone();
                let before = e.blocks[..part.block].iter().map(|b| if let Block::List(l) = b { l.len() } else { 0 }).sum::<usize>();
                let chosen = self.entry == Some((e.id, Some(before + part.at)));
                row.child(
                    div()
                        .id(("item", part.at))
                        .role(Role::Button)
                        .aria_label(item.title.clone())
                        .aria_description(item.subtitle.clone())
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .min_h(px(40.))
                        .mx(px(-10.))
                        .px(px(10.))
                        .rounded(px(10.))
                        .cursor_pointer()
                        .when(self.pointing(), |r| r.hover(|r| r.bg(look.hover)))
                        .when(chosen, |r| r.bg(look.surface))
                        .child(self.tile(&item, 28., 7., look.surface, window, cx))
                        .child(div().min_w_0().truncate().child(item.title.clone()))
                        .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).text_color(look.dim).child(item.subtitle.clone()))
                        .on_click(cx.listener(move |this, _, window, cx| this.activate(own.clone(), 0, window, cx))),
                )
            }
            Block::Image(path) => {
                let scale = window.scale_factor();
                let image = self.icons.get(path, Room::Within((460. * zoom() * scale) as u32, (320. * zoom() * scale) as u32));
                row.children(image.ready().map(|image| {
                    let size = image.size(0).map(|v| gpui_kit::px(v.0 as f32 / scale));
                    img(image).w(size.width).h(size.height).rounded(px(10.)).my(px(4.))
                }))
            }
        };
        self.end(at, part.last, row)
    }

    pub fn copy_entry(&mut self, id: EntryId, cx: &mut Context<Self>) {
        if let Some(e) = self.listed().entries.iter().find(|e| e.id == id) {
            let text = Some(e.text()).filter(|t| !t.is_empty()).unwrap_or_else(|| e.input.clone());
            self.copied = Some(id);
            cx.notify();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }
}

fn empty(block: &Block) -> bool {
    matches!(block, Block::Text(l) | Block::Output(l) if l.is_empty())
}

pub(crate) fn text(line: &Line, look: &Look) -> StyledText {
    marked(line, None, look)
}

/// With what a search was for behind the words.
fn marked(line: &Line, found: Option<&Filter>, look: &Look) -> StyledText {
    let mut all = String::new();
    let mut marks = vec![];
    for span in &line.0 {
        let start = all.len();
        all.extend(span.text.chars().take(MAX_LINE.saturating_sub(all.len())));
        if span.tone != Tone::Normal || span.bold {
            let weight = span.bold.then_some(FontWeight::MEDIUM);
            marks.push((start..all.len(), HighlightStyle { color: Some(look.tone(span.tone)), font_weight: weight, ..Default::default() }));
        }
    }
    // An empty line keeps its height.
    if all.is_empty() {
        all.push(' ');
        marks.clear();
    }
    let words = found.map(|f| f.marks(&all)).unwrap_or_default();
    if words.is_empty() {
        return StyledText::new(all).with_highlights(marks);
    }
    let mark = HighlightStyle { background_color: Some(look.accent.opacity(0.3)), ..Default::default() };
    let both: Vec<_> = combine_highlights(marks, words.into_iter().map(|w| (w, mark))).collect();
    StyledText::new(all).with_highlights(both)
}

/// "14:05" today, "3 Dec 14:05" on another day.
fn time(at: i64) -> String {
    let local = |seconds: i64| {
        // SAFETY: both pointers are valid for the call, and all-zero is a valid `tm`.
        unsafe {
            let mut out: libc::tm = std::mem::zeroed();
            libc::localtime_r(&seconds, &mut out);
            out
        }
    };
    let now = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs() as i64;
    let (then, now) = (local(at / 1000), local(now));
    let clock = format!("{:02}:{:02}", then.tm_hour, then.tm_min);
    if (then.tm_year, then.tm_yday) == (now.tm_year, now.tm_yday) {
        return clock;
    }
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][then.tm_mon.clamp(0, 11) as usize];
    format!("{} {month} {clock}", then.tm_mday)
}
