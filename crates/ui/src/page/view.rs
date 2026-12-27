//! How a page looks. Forms are in form.rs, pictures and charts in graphic.rs, and grids in grid.rs.
use super::sight::Spot;
use super::state::{Did, LONG, PERMISSIONS, State, Stop};
use super::{Long, Open};
use crate::home::text;
use crate::look::{Look, icon, mono, px, zoom};
use crate::panel::{Panel, all_hints, hints};
use gpui_kit::{prelude::*, *};
use launcher_core::Tone;
use launcher_core::page::{Body, Button, Row};
use std::{collections::HashMap, ops::Range};

const ROW: f32 = 46.;
/// Between the things in a row, and between the lines of its buttons.
const GAP: (f32, f32) = (12., 8.);
/// So much of a row is for what it says. Buttons that don't fit beside that stand below it.
const SAYS: f32 = 0.4;
/// The small buttons, in rows and between cards: their height, and what they have beside the label.
const SMALL: (f32, f32) = (32., 22.);
/// So many different labels are measured to know how high the rows of a long list are.
const LABELS: usize = 200;
/// Of a table.
const LINE: f32 = 30.;
/// How many rows of a long list or table are visible at once.
const VISIBLE: usize = 9;
/// The buttons below the page get so much room, which is three rows. More of them scroll.
const BAR: f32 = 172.;
/// So much of a long title is left beside many tabs.
const TITLE: f32 = 140.;
/// How much of its colour a button has as long as it can't be pressed.
const PALE: f32 = 0.15;
/// Below this width the two columns are one.
const NARROW: f32 = 640.;

impl Panel {
    /// Everything inside the panel while a page is open.
    pub fn page_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.page_rests(cx);
        let (look, wide) = (Look::of(cx), f32::from(self.room().width) / zoom() - 38.);
        let Some(open) = &mut self.page else { return div().into_any_element() };
        // One that was clicked is in sight already, and stays below the mouse.
        if !open.mouse && open.tabs.1.replace(open.state.page.tab) != Some(open.state.page.tab) {
            open.tabs.0.scroll_to_item(open.state.page.tab);
        }
        let two = open.state.page.columns == 2 && wide >= NARROW;
        let width = if two { (wide - 18.) / 2. } else { wide };
        for (card, shown) in open.state.page.cards.iter().zip(&open.state.shown) {
            if shown.len() > LONG {
                let high = if let Body::List { rows, .. } = &card.body { tallest(rows, width, window) } else { LINE };
                let new = || Long { handle: UniformListScrollHandle::new(), high };
                open.lists.entry(card.id.clone()).or_insert_with(new).high = high;
            } else {
                open.lists.remove(&card.id);
            }
            if let Body::Gallery { .. } = card.body {
                open.state.across.insert(card.id.clone(), super::graphic::across(width));
            }
        }
        self.page_shaders(width, super::graphic::shader_height(width), window, cx);
        let Some(open) = &self.page else { return div().into_any_element() };
        let column = |side: Option<u8>, cx: &mut Context<Self>| {
            let all = open.state.page.cards.iter().enumerate().filter(|(_, c)| side.is_none_or(|s| open.state.column(c) == s));
            let all: Vec<_> = all.map(|(i, _)| self.page_card(open, i, width, &look, window, cx)).collect();
            div().flex_1().min_w_0().flex().flex_col().gap(px(18.)).children(all)
        };
        let columns: Vec<_> = if two { vec![column(Some(0), cx), column(Some(1), cx)] } else { vec![column(None, cx)] };
        let scroll = &open.cards.scroll;
        let content = div().relative().px(px(18.)).pt(px(12.)).pb(px(18.)).child(open.cards.start());
        let content = content.child(div().flex().gap(px(18.)).children(columns));
        let body = div().id("page").min_h_0().overflow_y_scroll().track_scroll(scroll).child(content);
        let body = div().relative().flex().flex_col().min_h_0().child(body).child(more(scroll.clone(), &look));
        let body = match (super::grid::alone(&open.state), open.state.page.cards.first()) {
            (Some(lines), Some(card)) => {
                open.cards.forget();
                self.page_screen(lines, &card.id, &look, cx)
            }
            _ => body,
        };
        let buttons = &open.state.page.buttons;
        let row = (!buttons.is_empty()).then(|| {
            let scroll = &open.bar.scroll;
            let one = |(i, b): (usize, &Button)| self.page_button(open, Stop::Button(i), &b.label, b.tone, false, &look, cx);
            let all: Vec<_> = buttons.iter().enumerate().map(one).collect();
            let all = div().relative().flex().flex_wrap().gap(px(8.)).px(px(18.)).py(px(12.)).child(open.bar.start()).children(all);
            let bar = div().id("bar").max_h(px(BAR)).overflow_y_scroll().track_scroll(scroll).child(all);
            div().relative().flex_none().border_t_1().border_color(look.line).child(bar).child(more(scroll.clone(), &look))
        });
        // A question that says it all in its title.
        let body = (!open.state.page.cards.is_empty()).then_some(body);
        let row = row.map(|r| if body.is_none() { r.border_t_0() } else { r });
        let foot = match open.asleep {
            true => hints(&[("Tab", "use this page"), ("Esc", "close it")], self.width(), window, &look),
            false => foot(open, !self.page_left_once, &look),
        };
        // Over everything: the click that takes the page does nothing else, whatever lies there.
        let take = div().id("take").absolute().inset_0().block_mouse_except_scroll().cursor_pointer();
        let take = take.on_click(cx.listener(|this, _, window, cx| this.page_wake(window, cx)));
        let me = cx.weak_entity();
        let drawn = move |_: Bounds<Pixels>, window: &mut Window, cx: &mut App| drop(me.update(cx, |this, cx| this.page_drawn(window, cx)));
        // Not below a question of the launcher: a page that comes and goes would move its buttons.
        let next = self.behind.as_ref().filter(|_| !open.asks());
        let next = next.map(|b| line(&b.state, "", "comes when you close this page", &look));
        div()
            .relative()
            .track_focus(&open.focus)
            .capture_any_mouse_down(cx.listener(|this, _, window, cx| this.page_pressed(window, cx)))
            .flex()
            .flex_col()
            .min_h_0()
            .when(self.page_fills(), |d| d.flex_1())
            .child(self.page_head(open, &look, window, cx))
            .children(body)
            .children(row)
            .children(next)
            .child(foot)
            .children(open.asleep.then_some(take))
            .child(canvas(drawn, |_, _, _, _| {}).absolute().size_0()) // The last one, when all the others have their places.
            .into_any_element()
    }

    /// One line about a page without the keyboard, while the results or the log have the room.
    pub fn page_late(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (open, look) = (self.page.as_ref().filter(|p| p.asleep && !self.page_folded())?, Look::of(cx));
        let line = line(&open.state, "Ctrl+O", "open it", &look).id("late").cursor_pointer().hover(move |l| l.bg(look.hover));
        Some(line.on_click(cx.listener(|this, _, window, cx| this.page_wake(window, cx))).into_any_element())
    }

    fn page_head(&self, open: &Open, look: &Look, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let page = &open.state.page;
        // If there isn't room for everything, the title gives way first, but not a short one, and not all of a long one.
        let start: String = page.title.chars().take(40).map(|c| if c == '\n' { ' ' } else { c }).collect();
        let mut run = window.text_style().to_run(start.len());
        run.font.weight = FontWeight::SEMIBOLD;
        let least = window.text_system().shape_line(start.into(), px(20.), &[run], None).width().ceil().min(px(TITLE));
        let (hover, ours) = (look.hover, page.by == PERMISSIONS);
        let title = div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child(page.title.clone());
        // What the launcher asks is never cut, however many parts the page has. They get a line of their own.
        let mut title = if ours { title.min_w_0() } else { title.min_w(least).truncate() };
        title.style().flex_shrink = Some(1000.);
        let tabs = page.tabs.iter().enumerate().map(|(i, t)| {
            let on = i == page.tab;
            div()
                .id(SharedString::from(format!("tab {i} {t}"))) // Another one in its place isn't the one that was clicked.
                .h(px(44.))
                .px(px(14.))
                .flex()
                .flex_none()
                .items_center()
                .when(i == 0 && !ours, |t| t.ml_auto()) // At the right side, but only while there is room: what doesn't fit is there to be scrolled to.
                .rounded(px(10.))
                .cursor_pointer()
                .text_color(if on { look.fg } else { look.dim })
                .map(|t| if on { t.bg(soft(look)).font_weight(FontWeight::MEDIUM) } else { t.hover(move |t| t.bg(hover)) })
                .child(t.clone())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(open) = &mut this.page {
                        let did = open.state.tab(i);
                        this.page_did(did, window, cx);
                    }
                }))
        });
        let tabs: Vec<_> = tabs.collect();
        let back = div()
            .id("back")
            .size(px(44.))
            .ml(px(-10.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(10.))
            .cursor_pointer()
            .hover(move |b| b.bg(hover))
            .child(svg().path(icon("back")).size(px(20.)).text_color(look.fg))
            .on_click(cx.listener(|this, _, window, cx| {
                this.page_did(Did::Close, window, cx);
            }));
        // Who made this page. Only the launcher writes here, and only its own question has the colour.
        let by = div().flex_none().text_size(px(13.)).child(page.by.clone()).map(|b| match ours {
            true => b.px(px(8.)).py(px(2.)).rounded(px(6.)).bg(look.accent).text_color(look.bg),
            false => b.text_color(look.dim),
        });
        let below = ours && !tabs.is_empty();
        let tabs = div().id("tabs").flex().gap(px(4.)).overflow_x_scroll().track_scroll(&open.tabs.0).children(tabs);
        let tabs = div().relative().flex_auto().min_w_0().child(tabs).child(sides(open.tabs.0.clone(), look.bg));
        let line = div().flex().items_center().gap(px(12.)).child(back).child(title).child(by);
        let head = div().flex_none().px(px(18.)).py(px(8.)).border_b_1().border_color(if ours { look.accent } else { look.line });
        if below { head.child(line).child(tabs.mt(px(4.))) } else { head.child(line.child(tabs)) }
    }

    /// `width` is what the card has, for things that have to fit.
    fn page_card(&self, open: &Open, c: usize, width: f32, look: &Look, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let card = &open.state.page.cards[c];
        let dim = |t: String| div().text_color(look.dim).child(t);
        let body = match &card.body {
            Body::Text(lines) => div().children(lines.iter().map(|l| div().child(text(l, look)))).into_any_element(),
            Body::Stat { value, label, tone } => div()
                .child(
                    div()
                        .font_family(mono())
                        .text_size(px(40.))
                        .line_height(relative(1.15))
                        .text_color(look.tone(*tone))
                        .child(value.clone()),
                )
                .child(dim(label.clone()))
                .into_any_element(),
            Body::Progress { value, label } => {
                let part = if value.is_finite() { value.clamp(0., 1.) } else { 0. };
                let bar = div().h_full().w(relative(part)).rounded(px(4.)).bg(look.accent);
                div()
                    .when(!label.is_empty(), |d| d.child(div().mb(px(6.)).child(label.clone())))
                    .child(div().h(px(8.)).rounded(px(4.)).bg(soft(look)).child(bar))
                    .into_any_element()
            }
            Body::Code { text, language } => {
                let bg = look.bg;
                // A little darker than the background, and in a light theme a little lighter.
                let bg = Hsla { l: if bg.l > 0.5 { bg.l * 0.7 + 0.3 } else { bg.l * 0.8 }, ..bg };
                let lines = text.replace('\t', "  ");
                let lines = lines.lines().map(|l| div().child(if l.is_empty() { " ".to_string() } else { l.to_string() }));
                let code =
                    div().id(("code", c)).p(px(14.)).rounded(px(10.)).bg(bg).overflow_x_scroll().whitespace_nowrap().font_family(mono());
                let code = code.text_size(px(14.)).line_height(relative(1.55)).children(lines);
                let language = (!language.is_empty()).then(|| dim(language.clone()).mt(px(4.)).text_size(px(13.)));
                div().child(code).children(language).into_any_element()
            }
            Body::List { .. } => self.page_list(open, c, look, cx).into_any_element(),
            Body::Table { .. } => self.page_table(open, c, look, cx).into_any_element(),
            Body::Form { submit, fields } => {
                let mut all: Vec<_> = (0..fields.len()).map(|f| self.page_field(open, c, f, look, cx)).collect();
                let form = || div().flex().flex_col().gap(px(12.));
                if !submit.is_empty() {
                    let button = self.page_button(open, Stop::Submit(c), submit, Tone::Accent, false, look, cx);
                    // Whoever is at the last field sees the button too, so that Enter there sends the form.
                    let (last, whole) = (all.pop(), open.cards.mark(Spot::With(Stop::Field(c, all.len()))));
                    all.push(form().relative().children(last).child(div().flex().child(button)).child(whole).into_any_element());
                }
                form().children(all).into_any_element()
            }
            Body::Buttons(all) => {
                let one = |(i, b): (usize, &Button)| self.page_button(open, Stop::CardButton(c, i), &b.label, b.tone, true, look, cx);
                let all: Vec<_> = all.iter().enumerate().map(one).collect();
                div().flex().flex_wrap().gap(px(8.)).children(all).into_any_element()
            }
            Body::Image(_) | Body::Gallery { .. } | Body::Chart { .. } | Body::Grid(_) | Body::Shader { .. } => {
                self.page_graphic(open, c, width, look, window, cx)
            }
        };
        let title = (!card.title.is_empty())
            .then(|| div().mb(px(6.)).text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(card.title.clone()));
        // Buttons belong to what is above them, and stand a little closer to it.
        let close = matches!(card.body, Body::Buttons(_)) && card.title.is_empty();
        div().when(close, |d| d.mt(px(-8.))).children(title).child(body).into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn page_button(
        &self,
        open: &Open,
        stop: Stop,
        label: &str,
        tone: Tone,
        small: bool,
        look: &Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (hover, main) = (look.hover, tone == Tone::Accent && !small);
        let waits = !open.state.counts(stop, open.state.rested());
        let radius = if small { 8. } else { 10. };
        let button = div()
            .id(name(stop))
            .relative()
            .flex()
            .flex_none()
            .max_w_full()
            .items_center()
            .h(px(if small { SMALL.0 } else { 44. }))
            .px(px(if small { 10. } else { 16. }))
            .rounded(px(radius))
            .border_1()
            .cursor_pointer()
            .font_weight(FontWeight::MEDIUM)
            .when(small, |b| b.text_size(px(13.)))
            .map(|b| match main {
                // It can't be pressed yet. What it says can be read all the same.
                true if waits => b.bg(look.accent.opacity(PALE)).border_color(look.accent.opacity(0.5)).text_color(look.fg),
                true => b.bg(look.accent).border_color(look.accent).text_color(look.bg),
                false => b.border_color(look.fg.opacity(0.28)).text_color(look.tone(tone)).hover(move |b| b.bg(hover)),
            })
            .child(div().min_w_0().truncate().child(label.to_string()))
            .child(open.room(stop).mark(Spot::Of(stop)))
            .children(ring(open, stop, radius, look));
        clicks(button, stop, move |s| s.activate(stop), cx).into_any_element()
    }

    fn page_list(&self, open: &Open, c: usize, look: &Look, cx: &mut Context<Self>) -> Div {
        let (Body::List { search, empty, .. }, shown) = (&open.state.page.cards[c].body, open.state.shown[c].len()) else { return div() };
        let nothing = if open.state.text(Stop::Search(c)).trim().is_empty() { empty.clone() } else { "Nothing found.".into() };
        div()
            .when(*search, |d| {
                let stop = Stop::Search(c);
                // With the first rows below it, or nobody sees what is found.
                let rows = open.cards.mark(Spot::With(stop));
                let high = if shown == 0 { 28. } else { ROW * shown.min(3) as f32 };
                let rows = div().absolute().top_0().left_0().w_full().h(px(52. + high)).child(rows);
                d.child(div().relative().mb(px(8.)).child(self.page_text(open, stop, look, cx)).child(rows))
            })
            .when(shown == 0, |d| d.child(div().text_color(look.dim).child(nothing)))
            .when(shown > 0, |d| {
                let Some(list) = open.lists.get(&open.state.page.cards[c].id) else {
                    let rows: Vec<_> = (0..shown).filter_map(|i| self.page_row(c, i, cx)).collect();
                    return d.child(div().mx(px(-10.)).children(rows));
                };
                let row = move |this: &mut Self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>| {
                    range.filter_map(|i| this.page_row(c, i, cx)).collect::<Vec<_>>()
                };
                let rows = uniform_list(("list", c), shown, cx.processor(row));
                d.child(long(open, c, list, rows, look).mx(px(-10.)))
            })
    }

    fn page_row(&self, c: usize, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (open, look) = (self.page.as_ref()?, Look::of(cx));
        let (Body::List { rows, .. }, r) = (&open.state.page.cards.get(c)?.body, *open.state.shown.get(c)?.get(at)?) else { return None };
        let (row, stop) = (rows.get(r)?, Stop::Row(c, r));
        let high = open.lists.get(&open.state.page.cards[c].id).map(|l| l.high);
        // A row is one or the other. If it says both, it is a switch.
        let check = row.check.filter(|_| row.on.is_none());
        let (chosen, done, hover) = (open.state.focus == Some(stop), check == Some(true), look.hover);
        let buttons = row.buttons.iter().enumerate();
        let buttons =
            buttons.map(|(b, button)| self.page_button(open, Stop::RowButton(c, r, b), &button.label, button.tone, true, &look, cx));
        let buttons: Vec<_> = buttons.collect();
        let title = div().min_w_0().truncate().child(row.title.clone()).map(|t| match done {
            true => t.line_through().text_color(look.dim),
            false => t.font_weight(if check.is_some() { FontWeight::NORMAL } else { FontWeight::MEDIUM }),
        });
        let subtitle = div().flex_1().min_w_0().truncate().text_size(px(14.)).text_color(look.dim).child(row.subtitle.clone());
        let all = |things: Vec<AnyElement>| div().flex().gap_x(px(GAP.0)).gap_y(px(GAP.1)).children(things);
        let says = div()
            .flex_1()
            .min_w(relative(SAYS))
            .flex()
            .items_center()
            .gap(px(GAP.0))
            .children(check.map(|on| tick(on, &look)))
            .children(row.on.map(|on| super::form::switch(on, &look)))
            .child(div().flex_1().min_w(relative(SAYS)).flex().items_baseline().gap(px(10.)).child(title).child(subtitle))
            .child(div().min_w_0().truncate().text_size(px(13.)).text_color(look.dim).child(row.note.clone()))
            .children((!row.value.is_empty()).then(|| {
                let value =
                    div().flex_none().max_w(relative(0.5)).truncate().font_family(mono()).text_size(px(22.)).line_height(relative(1.2));
                value.text_color(look.fg).child(row.value.clone())
            }));
        let element = div()
            .id(name(stop))
            .relative()
            .map(|r| match high {
                Some(high) => r.h(px(high)).overflow_hidden(),
                None => r.min_h(px(ROW)),
            })
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .content_center()
            .gap_x(px(GAP.0))
            .gap_y(px(GAP.1))
            .px(px(10.))
            .py(px((ROW - SMALL.0) / 2.))
            .rounded(px(10.))
            .cursor_pointer()
            .map(|r| if chosen { r.bg(soft(&look)) } else { r.hover(move |r| r.bg(hover)) })
            .child(says)
            .children((!buttons.is_empty()).then(|| all(buttons).max_w_full().flex_wrap()))
            .children(row.left.map(|left| {
                let part = if left.is_finite() { left.clamp(0., 1.) } else { 0. };
                let bar = div().h_full().w(relative(part)).rounded(px(1.)).bg(look.accent);
                div().absolute().left(px(10.)).right(px(10.)).bottom(px(2.)).h(px(2.)).rounded(px(1.)).bg(soft(&look)).child(bar)
            }))
            .child(open.cards.mark(Spot::Of(stop)));
        // On a row with a box or a switch, a click means that.
        let act = move |s: &mut State| match s.check(c, r) {
            Did::Nothing => s.activate(stop),
            did => did,
        };
        Some(clicks(element, stop, act, cx).into_any_element())
    }

    fn page_table(&self, open: &Open, c: usize, look: &Look, cx: &mut Context<Self>) -> Div {
        let card = &open.state.page.cards[c];
        let Body::Table { head, rows, sort } = &card.body else { return div() };
        let (wide, shown) = (widths(head, rows), open.state.shown[c].len());
        let sorted = open.state.sort.get(&card.id).copied();
        let heads = head.iter().enumerate().map(|(n, h)| {
            let arrow = sorted.filter(|s| s.0 == n).map(|s| if s.1 { " ↓" } else { " ↑" }).unwrap_or_default();
            let stop = Stop::Head(c, n);
            let head = div().relative().child(div().truncate().child(format!("{h}{arrow}"))).child(open.cards.mark(Spot::Of(stop)));
            let head = head.children(ring(open, stop, 4., look));
            let head = grow(head, wide[n]).id(name(stop));
            if *sort { clicks(head.cursor_pointer(), stop, move |s| s.activate(stop), cx) } else { head }
        });
        let heads: Vec<_> = heads.collect();
        let lines = move |this: &mut Self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>| {
            let look = Look::of(cx);
            let Some(open) = &this.page else { return vec![] };
            let Some(Body::Table { head, rows, .. }) = open.state.page.cards.get(c).map(|c| &c.body) else { return vec![] };
            let wide = widths(head, rows);
            let line = |i: usize| {
                let row = rows.get(*open.state.shown.get(c)?.get(i)?)?;
                let cells = wide.iter().enumerate().map(|(n, w)| grow(div().truncate().child(row.get(n).cloned().unwrap_or_default()), *w));
                let stop = Stop::Line(c, i);
                let line = div().h(px(LINE)).w_full().relative().flex().items_center().gap(px(16.)).border_t_1().border_color(look.hover);
                let line = line.children(cells).when(open.state.focus == Some(stop), |l| l.bg(soft(&look)));
                let click = cx.listener(move |this, _: &ClickEvent, window, cx| this.page_click(stop, |_| Did::Nothing, window, cx));
                Some(line.id(name(stop)).on_click(click).into_any_element())
            };
            range.filter_map(line).collect::<Vec<_>>()
        };
        div()
            .text_size(px(14.))
            .when(!head.is_empty(), |d| d.child(div().h(px(LINE)).flex().items_center().gap(px(16.)).text_color(look.dim).children(heads)))
            .when(shown > 0, |d| {
                let all = uniform_list(("table", c), shown, cx.processor(lines));
                d.child(match open.lists.get(&card.id) {
                    Some(list) => long(open, c, list, all, look),
                    None => div().child(all.h(px(shown as f32 * LINE))),
                })
            })
    }
}

/// A click on something. It counts only if the button of the mouse went down on the same thing.
pub fn clicks(thing: Stateful<Div>, stop: Stop, act: impl Fn(&mut State) -> Did + 'static, cx: &mut Context<Panel>) -> Stateful<Div> {
    thing.on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, _| this.page_down(stop))).on_click(cx.listener(
        move |this, _, window, cx| {
            cx.stop_propagation(); // The row below a button is something else.
            if this.page_same(stop, window) {
                this.page_click(stop, &act, window, cx);
            }
        },
    ))
}

/// What the Kit calls an element.
pub fn name(stop: Stop) -> SharedString {
    format!("{stop:?}").into()
}

/// For the empty part of a bar and for what is chosen. The colour for surfaces is hardly to be seen on a light panel.
pub fn soft(look: &Look) -> Hsla {
    look.fg.opacity(0.14)
}

/// Around what has the focus.
pub fn ring(open: &Open, stop: Stop, radius: f32, look: &Look) -> Option<impl IntoElement + use<>> {
    let ring = || div().absolute().inset(px(-4.)).rounded(px(radius + 3.)).border_2().border_color(look.accent);
    (open.state.focus == Some(stop)).then(ring)
}

fn tick(on: bool, look: &Look) -> Div {
    let tick = div().size(px(20.)).flex().flex_none().items_center().justify_center().rounded(px(5.)).border_1();
    match on {
        true => tick.bg(look.accent).border_color(look.accent).child(svg().path(icon("check")).size(px(16.)).text_color(look.bg)),
        false => tick.border_color(look.dim),
    }
}

/// A part of a list that scrolls by itself.
fn long(open: &Open, c: usize, list: &Long, rows: UniformList, look: &Look) -> Div {
    let scroll = list.handle.0.borrow().base_handle.clone();
    let rows = rows.track_scroll(&list.handle).h(px(VISIBLE as f32 * list.high.min(ROW)));
    div().relative().child(rows).child(more(scroll, look)).child(open.cards.mark(Spot::Rows(c)))
}

/// How high the rows of a long list are: as the one with the most lines of buttons. `width`: what a row has for its content.
fn tallest(rows: &[Row], width: f32, window: &Window) -> f32 {
    let mut known: HashMap<&str, f32> = HashMap::new();
    let mut high = ROW;
    for row in rows.iter().filter(|r| !r.buttons.is_empty()) {
        let mut all = Vec::with_capacity(row.buttons.len());
        for Button { label, .. } in &row.buttons {
            // A plugin mustn't let the window measure thousands of them again and again. Then each counts as wide as it may be.
            let measured = known.len() < LABELS;
            let wide = *known
                .entry(label.as_str())
                .or_insert_with(|| if measured { wide(label, window) } else { label.chars().count() as f32 * 14. });
            all.push((wide + SMALL.1).min(width));
        }
        high = high.max(ROW + lines(&all, width) as f32 * (SMALL.0 + GAP.1));
    }
    high
}
fn wide(label: &str, window: &Window) -> f32 {
    let label = label.replace('\n', " ");
    let mut run = window.text_style().to_run(label.len());
    run.font.weight = FontWeight::MEDIUM;
    let line = window.text_system().shape_line(label.into(), px(13.), &[run], None);
    f32::from(line.width().ceil()) / zoom() + 1.
}
/// How many lines of buttons stand below what a row says. None if there is room for them beside it.
fn lines(buttons: &[f32], width: f32) -> usize {
    let beside = buttons.iter().map(|b| b + GAP.0).sum::<f32>() + width * SAYS <= width;
    let mut left = 0.;
    let mut lines = 0;
    for wide in buttons.iter().filter(|_| !beside) {
        if lines == 0 || *wide > left {
            (lines, left) = (lines + 1, width);
        }
        left -= wide + GAP.0;
    }
    lines
}

/// Over a row that scrolls to the side: where it goes on, it fades into the color of the panel. A shadow would be a grey block there, because it ends
/// before the panel does.
fn sides(scroll: ScrollHandle, back: Hsla) -> impl IntoElement {
    let paint = move |area: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
        let (before, hidden) = (-scroll.offset().x, scroll.max_offset().x.abs());
        let wide = px(48.);
        let edge = |left: Pixels, angle: f32| {
            let soft = linear_gradient(angle, linear_color_stop(back.opacity(0.), 0.), linear_color_stop(back, 1.));
            fill(Bounds::new(point(left, area.top()), size(wide, area.size.height)), soft)
        };
        if before > px(1.) {
            window.paint_quad(edge(area.left(), 270.));
        }
        if hidden - before > px(1.) {
            window.paint_quad(edge(area.right() - wide, 90.));
        }
    };
    canvas(|_, _, _| {}, paint).absolute().inset_0()
}

/// Over something that scrolls: a bar at its side, and a soft edge where it goes on.
fn more(scroll: ScrollHandle, look: &Look) -> impl IntoElement + use<> {
    let deep = px(12.);
    // A shadow, because the colour of the glass isn't known.
    let (dark, bar) = (black().opacity(0.3), look.fg.opacity(0.3));
    let paint = move |area: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
        let (above, hidden) = (-scroll.offset().y, scroll.max_offset().y.abs());
        if hidden < px(1.) {
            return;
        }
        let edge = |top: Pixels, angle: f32| {
            let soft = linear_gradient(angle, linear_color_stop(dark.opacity(0.), 0.), linear_color_stop(dark, 1.));
            fill(Bounds::new(point(area.left(), top), size(area.size.width, deep)), soft)
        };
        if above > px(1.) {
            window.paint_quad(edge(area.top(), 0.));
        }
        if hidden - above > px(1.) {
            window.paint_quad(edge(area.bottom() - deep, 180.));
        }
        let part = |v: Pixels| area.size.height * (v / (area.size.height + hidden));
        let place = Bounds::new(point(area.right() - px(6.), area.top() + part(above)), size(px(3.), part(area.size.height)));
        window.paint_quad(fill(place, bar).corner_radii(px(1.5)));
    };
    canvas(|_, _, _| {}, paint).absolute().inset_0()
}

/// How much room each column of a table gets, by its longest text.
fn widths(head: &[String], rows: &[Vec<String>]) -> Vec<f32> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0).max(head.len());
    let length = |c: usize| rows.iter().take(50).filter_map(|r| r.get(c)).chain(head.get(c)).map(|t| t.chars().count()).max();
    (0..columns).map(|c| length(c).unwrap_or(0).clamp(3, 40) as f32).collect()
}
fn grow(mut cell: Div, part: f32) -> Div {
    cell.style().flex_grow = Some(part);
    cell.style().flex_shrink = Some(1.);
    cell.flex_basis(px(0.)).min_w_0()
}

/// About a page that isn't there in full.
fn line(state: &State, key: &str, what: &str, look: &Look) -> Div {
    let title = div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(state.page.title.clone());
    let by = div().flex_1().min_w_0().truncate().text_color(look.dim).child(state.page.by.clone());
    let what = div().flex_none().text_color(look.dim).child(what.to_string());
    let line = div().flex().flex_none().items_baseline().gap(px(10.)).px(px(18.)).py(px(8.)).border_t_1().border_color(look.line);
    let key = div().flex_none().font_family(mono()).font_weight(FontWeight::MEDIUM).child(key.to_string());
    line.text_size(px(14.)).child(title).child(by).child(key).child(what)
}

/// `first`: Escape hasn't been pressed just now.
fn foot(open: &Open, first: bool, look: &Look) -> Div {
    let state = &open.state;
    let page = &state.page;
    // While something is typed, a letter is a letter.
    let typing = state.focus.is_some_and(|s| state.typing(s).is_some());
    let named: Vec<(String, &str)> =
        page.keys.iter().filter(|k| !typing || k.0.starts_with("ctrl-")).map(|(k, t)| (key_name(k), t.as_str())).collect();
    let mut all = vec![("Esc", if first && state.back().is_some() { "back" } else { "back to the prompt" })];
    all.extend(state.hint());
    all.extend(named.iter().map(|(k, t)| (k.as_str(), *t)));
    let all_keys = state.takes_all();
    if let Some(goes) = state.tab_goes(&|s| open.side(s)) {
        all.push(("Tab", goes));
    } else if state.groups() > 1 && !all_keys {
        all.push(("Tab", "next"));
    }
    if page.tabs.len() > 1 && !all_keys {
        all.push(("Ctrl Tab", "next tab"));
    }
    // Far too many of them mustn't take the room from the page: three lines, and nothing of a fourth. Those that every page has come first.
    let (line, near) = (20., 4.);
    all_hints(&all, look).flex_wrap().gap_y(px(near)).line_height(px(line)).max_h(px(8. + 3. * (line + near))).overflow_hidden()
}

/// "ctrl-r" as people write it.
fn key_name(key: &str) -> String {
    let one = |part: &str| match part {
        "left" => "←".to_string(),
        "right" => "→".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        other => {
            let mut letters = other.chars();
            letters.next().map(|c| c.to_uppercase().collect::<String>() + letters.as_str()).unwrap_or_default()
        }
    };
    match key.split_once('-') {
        Some((a, b)) if !a.is_empty() && !b.is_empty() => format!("{} {}", one(a), one(b)),
        _ => one(key),
    }
}

#[cfg(test)]
mod tests {
    use super::{PALE, key_name, lines, widths};
    use launcher_core::theme::{Theme, contrast};

    #[test]
    fn buttons_of_a_row_stand_beside_it_or_below() {
        assert_eq!([lines(&[], 700.), lines(&[80.; 3], 700.), lines(&[80.; 5], 700.)], [0, 0, 1], "92 for each, and 280 for the title");
        assert_eq!([lines(&[80.; 8], 700.), lines(&[700.; 3], 700.), lines(&[400., 400., 100.], 700.)], [2, 3, 2]);
        assert_eq!(lines(&[338., 338.], 688.), 1, "to the last pixel");
    }

    /// Also a button that can't be pressed yet says what it does.
    #[test]
    fn a_pale_button_can_be_read() {
        for t in Theme::built_in() {
            let part = |c: u32, i: u32| (c >> (8 * i) & 255) as f32;
            let filled = (0..3).map(|i| ((part(t.bg, i) * (1. - PALE) + part(t.accent, i) * PALE) as u32) << (8 * i)).sum();
            assert!(contrast(t.fg, filled) >= 4.5, "{}: {}", t.name, contrast(t.fg, filled));
        }
    }

    #[test]
    fn keys_and_columns() {
        assert_eq!(["space", "ctrl-r", "left", "n", "-"].map(key_name), ["Space", "Ctrl R", "←", "N", "-"]);
        let rows = vec![vec!["a".to_string(), "x".repeat(99)], vec!["abcd".into()]];
        assert_eq!(widths(&["Name".into()], &rows), [4., 40.]);
    }
}
