//! The fields of a form.
use super::graphic::short;
use super::sight::Spot;
use super::state::{Did, State, Stop};
use super::view::{clicks, name, ring, soft};
use super::{Field, Open};
use crate::look::{Look, mono, px};
use crate::panel::Panel;
use gpui_kit::component::input::{Input as TextInput, InputState, Textarea};
use gpui_kit::{prelude::*, *};
use launcher_core::Tone;
use launcher_core::page::Input;
use std::ops::Range;

type Act = fn(&mut State, usize, usize) -> Did;

impl Panel {
    pub(super) fn page_field(&self, open: &Open, c: usize, f: usize, look: &Look, cx: &mut Context<Self>) -> AnyElement {
        let Some(field) = open.state.field(c, f) else { return div().into_any_element() };
        let (stop, look) = (Stop::Field(c, f), *look);
        let hover = look.hover;
        let (mark, whole) = (open.cards.mark(Spot::Of(stop)), open.cards.mark(Spot::With(stop)));
        let small = |t: &str, colour: Hsla| (!t.is_empty()).then(|| div().text_size(px(13.)).text_color(colour).child(t.to_string()));
        let about = || [small(&field.help, look.dim), small(&field.warn, look.tone(Tone::Warn))].into_iter().flatten();
        let click = |thing: Stateful<Div>, act: Act, cx: &mut Context<Self>| clicks(thing, stop, move |s| act(s, c, f), cx);
        let arrow = |sign: &'static str, act: Act, cx: &mut Context<Self>| {
            let arrow =
                div().id(SharedString::from(format!("{stop:?} {sign}"))).size(px(36.)).flex().flex_none().items_center().justify_center();
            click(arrow.rounded(px(8.)).cursor_pointer().hover(move |a| a.bg(hover)).child(sign), act, cx)
        };
        let arrows = |cx: &mut Context<Self>| (arrow("‹", |s, c, f| s.step(c, f, -1), cx), arrow("›", |s, c, f| s.step(c, f, 1), cx));
        let control = match &field.input {
            Input::Switch(on) => {
                let label = div().flex_1().min_w_0().child(field.label.clone()).children(about());
                let row = div().id(name(stop)).relative().flex().gap(px(12.)).py(px(4.)).cursor_pointer().child(whole);
                let row = row.child(switch(*on, &look).child(mark).children(ring(open, stop, 12., &look))).child(label);
                return click(row, |s, c, f| s.activate(Stop::Field(c, f)), cx).into_any_element();
            }
            Input::Text { .. } | Input::Secret { .. } => self.page_text(open, stop, &look, cx),
            Input::Folder(_) | Input::File(_) => {
                let choose =
                    div().id(SharedString::from(format!("{stop:?} choose"))).flex().flex_none().items_center().h(px(44.)).px(px(16.));
                let choose =
                    choose.rounded(px(10.)).border_1().border_color(look.fg.opacity(0.28)).cursor_pointer().hover(move |b| b.bg(hover));
                let choose = click(choose.child("Choose"), |_, c, f| Did::Pick(c, f), cx);
                div()
                    .flex()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(self.page_text(open, stop, &look, cx)))
                    .child(choose)
                    .into_any_element()
            }
            // All of them, as long as that is clear at a glance.
            Input::Choice { value, options } if options.len() <= 8 && options.iter().map(|o| o.chars().count() + 4).sum::<usize>() < 90 => {
                let all = options.iter().enumerate().map(|(i, o)| {
                    let (on, new) = (o == value, o.clone());
                    let option = div()
                        .id(SharedString::from(format!("{stop:?} {i} {o}")))
                        .h(px(36.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .rounded(px(8.));
                    let option = option.cursor_pointer().child(o.clone()).map(|d| match on {
                        true => d.bg(soft(&look)).font_weight(FontWeight::MEDIUM),
                        false => d.text_color(look.dim).hover(move |d| d.bg(hover)),
                    });
                    clicks(option, stop, move |s| s.set(c, f, new.clone().into()), cx)
                });
                let all: Vec<_> = all.collect();
                div().flex().child(boxed(open, stop, &look).p(px(3.)).flex_wrap().gap(px(2.)).children(all)).into_any_element()
            }
            Input::Choice { value, options } => {
                let at = options.iter().position(|o| o == value).map(|i| format!("{} of {}", i + 1, options.len()));
                let value = div().flex_1().min_w_0().truncate().text_center().child(value.clone());
                let count = div().flex_none().text_size(px(13.)).text_color(look.dim).children(at);
                let (back, on) = arrows(cx);
                boxed(open, stop, &look)
                    .p(px(3.))
                    .items_center()
                    .gap(px(8.))
                    .child(back)
                    .child(value)
                    .child(count)
                    .child(on)
                    .into_any_element()
            }
            Input::Date(date) => {
                let shown =
                    date.parse::<jiff::civil::Date>().map(|d| d.strftime("%a %-d %B %Y").to_string()).unwrap_or_else(|_| "No date".into());
                let shown = div().w(px(190.)).text_center().text_color(if date.is_empty() { look.dim } else { look.fg }).child(shown);
                let (back, on) = arrows(cx);
                div().flex().child(boxed(open, stop, &look).p(px(3.)).items_center().child(back).child(shown).child(on)).into_any_element()
            }
            Input::Slider { value, min, max, .. } => {
                let (value, min, max) = (*value, *min, *max);
                let part = if max > min { ((value - min) / (max - min)).clamp(0., 1.) } else { 0. };
                let bar = || div().absolute().top(px(13.)).left_0().h(px(4.)).rounded(px(2.));
                let knob = div().absolute().top(px(7.)).left(relative(part)).ml(px(-8.)).size(px(16.)).rounded(px(8.)).bg(look.accent);
                let track = div().relative().h(px(30.)).mx(px(8.)).child(bar().w_full().bg(soft(&look)));
                let track = track.child(bar().w(relative(part)).bg(look.accent)).child(knob);
                let track = track.child(self.page_pointer(stop, move |s, x| s.slide(c, f, x), cx));
                let head = div().flex().justify_between().child(field.label.clone());
                let head = head.child(div().font_family(mono()).text_color(look.dim).child(short(value)));
                let track = div().relative().mt(px(5.)).child(track).child(mark).children(ring(open, stop, 8., &look));
                return div().relative().child(whole).text_size(px(14.)).child(head).child(track).children(about()).into_any_element();
            }
        };
        let label = (!field.label.is_empty()).then(|| div().mb(px(4.)).text_size(px(14.)).child(field.label.clone()));
        let control = div().relative().child(control).child(mark);
        div().relative().child(whole).children(label).child(control).children(about()).into_any_element()
    }

    pub(super) fn page_text(&self, open: &Open, stop: Stop, look: &Look, cx: &App) -> AnyElement {
        let text = open.state.name(stop).and_then(|n| open.texts.get(&n)).map(|t| match &t.input {
            Field::One(input) => {
                let hint = open.state.placeholder(stop);
                let field = TextInput::new(input).appearance(false).px_0().h(px(42.)).text_size(px(16.)).aria_label(hint.clone());
                let hint = input.read(cx).value().is_empty().then(|| div().min_w_0().truncate().text_size(px(16.)).child(hint));
                let hint = hint.map(|h| div().absolute().inset_0().flex().items_center().text_color(look.dim).child(h));
                let secret = t.secret.then(|| silent(input.clone()));
                div().relative().w_full().min_w_0().children(hint).child(field).children(secret).into_any_element()
            }
            Field::Many(input) => {
                let height = open.state.lines(stop).clamp(2, 12) as f32 * 24. + 12.;
                Textarea::new(input).appearance(false).px_0().h(px(height)).text_size(px(16.)).into_any_element()
            }
        });
        // Several lines bring some space of their own.
        let side = if open.state.typing(stop) == Some(true) { 2. } else { 12. };
        let mark = matches!(stop, Stop::Search(_)).then(|| open.cards.mark(Spot::Of(stop)));
        boxed(open, stop, look).children(mark).px(px(side)).min_h(px(44.)).items_center().w_full().children(text).into_any_element()
    }
}

/// For something that is on or off.
pub(super) fn switch(on: bool, look: &Look) -> Div {
    let knob = div().absolute().top(px(3.)).size(px(16.)).rounded(px(8.));
    let knob = if on { knob.right(px(3.)).bg(look.bg) } else { knob.left(px(3.)).bg(look.dim) };
    let switch = div().relative().flex_none().w(px(40.)).h(px(24.)).rounded(px(12.)).border_1().child(knob);
    if on { switch.bg(look.accent).border_color(look.accent) } else { switch.bg(look.surface).border_color(look.dim) }
}

/// Painted after a field for a secret, and so in charge of its text: an input method hears nothing of it. It could suggest it again somewhere else, or
/// send it away, and GPUI has no way to tell it what the field is for. Keys arrive as always.
fn silent(input: Entity<InputState>) -> impl IntoElement {
    let paint = move |bounds, _, window: &mut Window, cx: &mut App| {
        let focus = input.focus_handle(cx);
        window.handle_input(&focus, Silent(ElementInputHandler::new(bounds, input)), cx);
    };
    canvas(|_, _, _| {}, paint).absolute().size_0()
}

struct Silent(ElementInputHandler<InputState>);

#[rustfmt::skip]
impl InputHandler for Silent {
    /// This is all the difference.
    fn accepts_text_input(&mut self, _: &mut Window, _: &mut App) -> bool {
        false
    }
    fn selected_text_range(&mut self, disabled: bool, window: &mut Window, cx: &mut App) -> Option<UTF16Selection> {
        self.0.selected_text_range(disabled, window, cx)
    }
    fn marked_text_range(&mut self, window: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        self.0.marked_text_range(window, cx)
    }
    fn text_for_range(&mut self, range: Range<usize>, now: &mut Option<Range<usize>>, window: &mut Window, cx: &mut App) -> Option<String> {
        self.0.text_for_range(range, now, window, cx)
    }
    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, window: &mut Window, cx: &mut App) {
        self.0.replace_text_in_range(range, text, window, cx)
    }
    fn replace_and_mark_text_in_range(
        &mut self, range: Option<Range<usize>>, text: &str, selected: Option<Range<usize>>, window: &mut Window, cx: &mut App,
    ) {
        self.0.replace_and_mark_text_in_range(range, text, selected, window, cx)
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut App) {
        self.0.unmark_text(window, cx)
    }
    fn bounds_for_range(&mut self, range: Range<usize>, window: &mut Window, cx: &mut App) -> Option<Bounds<Pixels>> {
        self.0.bounds_for_range(range, window, cx)
    }
    fn character_index_for_point(&mut self, point: Point<Pixels>, window: &mut Window, cx: &mut App) -> Option<usize> {
        self.0.character_index_for_point(point, window, cx)
    }
}

/// The frame of a field, in the accent colour while it has the focus.
fn boxed(open: &Open, stop: Stop, look: &Look) -> Div {
    let on = open.state.focus == Some(stop);
    let frame = div().relative().flex().rounded(px(10.)).border_1().border_color(if on { look.accent } else { look.fg.opacity(0.28) });
    frame.bg(look.bg.opacity(0.6))
}
