//! How the panel looks: the prompt, the results, the last line with its keys, and the frame and shadow around it all.
//! What an empty prompt shows is in `home.rs`, a plugin's page in `page/view.rs`.
use super::{Below, EDGE, HEIGHT, Panel, RADIUS, ROW, above, careful};
use crate::icons::{Picture, Room};
use crate::log::items;
use crate::look::{Look, icon, mono, px, sans, zoom};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::{prelude::*, *};
use launcher_core::{Icon, Item, Kind, Source, State};
use std::ops::Range;
use std::time::Instant;

impl Panel {
    pub fn width(&self) -> Pixels {
        self.room().width
    }

    /// How many results fit.
    pub(super) fn shown(&self) -> usize {
        let most = self.window.as_ref().map_or(HEIGHT, |w| f32::from(w.size.height) / zoom());
        let page = if self.page.is_some() { 38. } else { 0. }; // The line about it.
        let room = ((most - 65. - 38. - 28. - page) / ROW) as usize;
        self.engine.config().results.clamp(1, room.max(1))
    }

    /// `line`: there is one below it. What comes next may bring its own.
    fn bar(&self, input: &Entity<InputState>, line: bool, look: &Look) -> impl IntoElement + use<> {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .px(px(18.))
            .py(px(8.))
            .when(line, |b| b.border_b_1().border_color(look.line))
            .font_family(mono())
            .child(div().text_size(px(24.)).font_weight(FontWeight::MEDIUM).text_color(look.accent).child("›"))
            .child(div().flex_1().min_w_0().child(Input::new(input).appearance(false).px_0().h(px(48.)).text_size(px(21.))))
    }

    fn list(&self, scroll: &UniformListScrollHandle, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let rows = cx.processor(|this: &mut Self, range: Range<usize>, window, cx| {
            range.filter_map(|i| this.result(i, window, cx)).collect::<Vec<_>>()
        });
        let height = self.items.len().min(self.shown()) as f32 * ROW;
        div()
            .flex_none()
            .px(px(8.))
            .pt(px(10.))
            .pb(px(18.))
            .when(self.nothing(), |d| d.child(div().px(px(10.)).text_color(Look::of(cx).dim).child("Nothing found")))
            .child(
                div()
                    .id("list")
                    .role(Role::ListBox)
                    .aria_label("Results")
                    .child(uniform_list("results", self.items.len(), rows).track_scroll(scroll).h(px(height))),
            )
    }

    fn result(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let item = self.items.get(i)?.clone();
        let look = Look::of(cx);
        let chosen = self.selected == Some(i);
        let web = item.kind == Kind::Web;
        if chosen && self.answered == self.search {
            self.marked.drawn(self.search, &item.id, Instant::now());
        }
        if careful(&item) && self.answered == self.search && self.drawn(i).is_none() {
            if self.drawn.0 != self.search {
                self.drawn = (self.search, vec![]);
            }
            self.drawn.1.push((i, Instant::now()));
        }
        let answer = item.kind == Kind::Answer;
        let kind = match item.kind {
            Kind::App => "App",
            Kind::Command if self.text.trim_start().starts_with('$') => "Shell",
            Kind::Command => "Command",
            Kind::Answer => "Keep in log",
            Kind::File => "File",
            Kind::Window => "Window",
            Kind::History => "History",
            Kind::Plugin => "Plugin",
            Kind::Web => "Web",
            Kind::Wallpaper => "Wallpaper",
            Kind::Event => "Event",
        };
        let title = div()
            .min_w_0()
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .when(answer, |t| t.font_family(mono()).font_weight(FontWeight::NORMAL).text_size(px(26.)).line_height(relative(1.2)))
            .child(highlighted(&item, &look));
        let row = div()
            // Not its number: a click that began on one result must not end on another.
            .id(SharedString::from(format!("{} {}", item.provider, item.id)))
            .role(Role::ListBoxOption)
            .aria_label(format!("{}, {kind}", item.title))
            .aria_description(item.subtitle.clone())
            .aria_selected(chosen)
            .aria_position_in_set(i + 1)
            .aria_size_of_set(self.items.len())
            .h(px(ROW))
            .w_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(10.))
            .rounded(px(10.))
            .cursor_pointer()
            .when(chosen, |r| r.bg(look.surface))
            .when(web && !chosen && self.pointing(), |r| r.hover(|r| r.bg(look.hover)))
            .child(self.tile(&item, 32., 8., if chosen { look.bg } else { look.surface }, window, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
                    .child(title)
                    .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).text_color(look.dim).child(item.subtitle.clone())),
            )
            .child(div().flex_none().text_size(px(13.)).text_color(look.dim).child(kind))
            // Only when the pointer really moves. One that rests where the window or the list appears also reports itself, and Enter would
            // then open what happens to be there.
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                // The pointer may lie there by chance, which is no reason to send something to the web. A click is.
                if this.pointer_moved(event, window, cx) && !web && this.selected != Some(i) {
                    (this.selected, this.picked) = (Some(i), true);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    if let Some(item) = this.items.get(i).cloned() {
                        this.open_menu(item, cx);
                    }
                }),
            )
            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                // The second click of two that were meant for what was here before.
                if this.filled.is_some() && click.click_count() > 1 {
                    return;
                }
                if let Some(item) = this.items.get(i).filter(|item| !careful(item) || this.read(i)).cloned() {
                    this.activate(item, 0, window, cx);
                }
            }));
        Some(row.into_any_element())
    }

    pub fn pointer_moved(&mut self, event: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = &mut self.window else { return false };
        let size = window.viewport_size();
        let moved = open.pointer.replace((event.position, size)).is_some_and(|(p, before)| p != event.position && before == size);
        if moved && !std::mem::replace(&mut open.pointing, true) {
            cx.notify();
        }
        moved
    }
    pub fn pointing(&self) -> bool {
        self.window.as_ref().is_some_and(|w| w.pointing)
    }

    /// The icon of an item on its rounded square. Icons from files bring their own shape.
    pub fn tile(&self, item: &Item, side: f32, radius: f32, bg: Hsla, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let empty = || div().size(px(side)).flex_none().into_any_element();
        let name = match &item.icon {
            // A picture that is on its way comes into an empty place. Another one in between would only flash.
            Icon::File(path) => match self.icons.get(path, Room::Square((side * zoom() * window.scale_factor()).round() as u32)) {
                Picture::Ready(image) => return img(image).size(px(side)).flex_none().into_any_element(),
                Picture::Reading => return empty(),
                Picture::None => "app",
            },
            // Not looked for yet.
            Icon::Builtin(name) if name.is_empty() => return empty(),
            Icon::Builtin(name) => name.as_str(),
            Icon::None => match item.kind {
                Kind::App => "app",
                Kind::Command => "command",
                Kind::Answer => "sum",
                Kind::File => "file",
                Kind::Window => "window",
                Kind::History => "history",
                Kind::Plugin => "plugin",
                Kind::Web => "search",
                Kind::Wallpaper => "app",
                Kind::Event => "calendar",
            },
        };
        let line = if side > 36. { 24. } else { 20. };
        let fg = Look::of(cx).fg;
        div()
            .size(px(side))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius))
            .bg(bg)
            .child(svg().path(icon(name)).size(px(line)).text_color(fg))
            .into_any_element()
    }

    /// The search is over and has found nothing.
    fn nothing(&self) -> bool {
        self.items.is_empty() && self.answered == self.search && self.whole
    }

    /// The last line, if the user wants it: the keys, and at its right perhaps the line of a plugin.
    fn foot(&self, window: &Window, look: &Look, cx: &mut Context<Self>) -> Option<Div> {
        let (keys, last) = (self.engine.config().window.keys, self.status_last(look, cx));
        if !keys && last.is_none() {
            return None;
        }
        // The line of a plugin gets what the keys leave. Only the space in front of it is always there.
        let room = self.width() - px(if last.is_some() { APART } else { 0. });
        let foot = if keys { self.foot_keys(room, window, look) } else { all_hints(&[], look) };
        // At the bottom also when nothing fills what is above it, see `steady.rs`.
        Some(foot.mt_auto().children(last))
    }

    fn foot_keys(&self, room: Pixels, window: &Window, look: &Look) -> Div {
        let hints = |keys: &[(&str, &str)], look: &Look| hints(keys, room, window, look);
        if self.menu.is_some() {
            return hints(&[("↑ ↓", "choose"), ("Enter", "do it"), ("←", "back")], look);
        }
        if let Some((id, item)) = self.entry
            && let Ok(at) = self.listed().find(id)
        {
            let entry = &self.listed().entries[at];
            let enter = if item.is_some() { "open" } else { "use it again" };
            let copy = match self.copied == Some(id) {
                _ if entry.state == State::Running => "stop",
                true => "copied",
                false => "copy",
            };
            let some =
                [("↑ ↓", "choose"), ("Enter", enter), ("Tab", "what is in it"), ("Ctrl+C", copy), ("Del", "remove"), ("Esc", "back")];
            let does = |key: &str| match key {
                "Tab" => items(entry).next().is_some(),
                "Enter" => item.is_some() || !matches!(entry.source, Source::App { .. }),
                _ => true,
            };
            let some: Vec<_> = some.into_iter().filter(|(key, _)| does(key)).collect();
            return hints(&some, look);
        }
        if self.status.is_chosen() {
            return hints(&[("↑ ↓", "choose"), ("Enter", "do it"), ("Esc", "back")], look);
        }
        if self.example.is_some() {
            return hints(&[("↑ ↓", "choose"), ("Enter", "into the prompt"), ("Esc", "back")], look);
        }
        if self.pin.is_some() {
            return hints(&[("← →", "choose"), ("Enter", "open"), ("Esc", "back")], look);
        }
        let (filtered, home) = (self.found().is_some(), self.below != Below::Results);
        if self.searching() || (filtered && home) {
            let found = (filtered && !self.listed().entries.is_empty()).then_some(("↓", "what was found"));
            let back = ("Esc", if self.searching() { "clear" } else { "the whole log" });
            return hints(&found.into_iter().chain([back]).collect::<Vec<_>>(), look);
        }
        if home {
            let last = (!self.history.is_empty()).then_some(("↑", "last command"));
            let down = match self.log.entries.is_empty() {
                _ if self.folded() => Some(("↓", "show it all")),
                false => Some(("↓", "the log")),
                true => (!self.examples().is_empty()).then_some(("↓", "the examples")),
            };
            let help = Some(("help", "everything you can type"));
            let status = self.status.waiting().then_some(("status", "lines of plugins"));
            let some: Vec<_> = [last, down, status, help, Some(("Esc", "close"))].into_iter().flatten().collect();
            return hints(&some, look);
        }
        let chosen = self.selected.and_then(|i| self.items.get(i));
        let enter = match chosen.map(|item| item.kind) {
            Some(Kind::Answer) => "keep in log",
            Some(Kind::Web) => "search the web",
            Some(Kind::App | Kind::File | Kind::Window) => "open",
            _ => "run",
        };
        if self.nothing() {
            return hints(&[("Esc", "clear")], look);
        }
        if self.items.iter().all(|i| i.kind == Kind::Web) {
            let key = if self.selected.is_some() { "Enter" } else { "↓ Enter" };
            return hints(&[(key, "search the web"), ("Esc", "clear")], look);
        }
        let more = chosen.is_some_and(|i| !i.more.is_empty()).then_some(("→", "more"));
        let some = [Some(("↑ ↓", "choose")), Some(("Enter", enter)), Some(("Tab", "complete")), more, Some(("Esc", "clear"))];
        hints(&some.into_iter().flatten().collect::<Vec<_>>(), look)
    }
}

/// The size of the letters in the last line, the room between a key and what it does, and the room between two keys and at both ends.
const SMALL: f32 = 13.;
const NEAR: f32 = 5.;
const APART: f32 = 18.;

/// The last line of the panel: keys, and what they do, as far as there is room for them.
pub(crate) fn hints(keys: &[(&str, &str)], room: Pixels, window: &Window, look: &Look) -> Div {
    let wide = |text: &str, family, weight| {
        let mut run = window.text_style().to_run(text.len());
        (run.font.family, run.font.weight) = (family, weight);
        window.text_system().shape_line(text.to_string().into(), px(SMALL), &[run], None).width()
    };
    let wide = |(key, text): &(&str, &str)| wide(key, mono(), FontWeight::MEDIUM) + px(NEAR) + wide(text, sans(), FontWeight::NORMAL);
    let all: Vec<_> = keys.iter().map(|k| (k.0, f32::from(wide(k).ceil()))).collect();
    let there = fit(&all, f32::from(room - px(2. * APART)) - 2., f32::from(px(APART)));
    all_hints(&there.into_iter().map(|i| keys[i]).collect::<Vec<_>>(), look)
}

/// Those that there is room for, by their keys and widths. The last ones leave first, but the way out stays in any case, and "help" is the last to go.
fn fit(keys: &[(&str, f32)], room: f32, apart: f32) -> Vec<usize> {
    let rank = |key: &str| ["Esc", "help"].iter().position(|k| *k == key).unwrap_or(2);
    let mut order: Vec<usize> = (0..keys.len()).collect();
    order.sort_by_key(|i| rank(keys[*i].0));
    let mut left = room + apart;
    let mut there: Vec<usize> = order
        .into_iter()
        .take_while(|i| {
            left -= keys[*i].1 + apart;
            left >= 0. || keys[*i].0 == "Esc"
        })
        .collect();
    there.sort();
    there
}

/// All of them, also when that takes several lines. One that is longer than a line ends with "…".
pub(crate) fn all_hints(keys: &[(&str, &str)], look: &Look) -> Div {
    let hint = |(key, text): &(&str, &str)| {
        let key = div().flex_none().font_family(mono()).font_weight(FontWeight::MEDIUM).text_color(look.fg).child(key.to_string());
        div()
            .flex()
            .min_w_0()
            .max_w_full()
            .items_baseline()
            .gap(px(NEAR))
            .child(key)
            .child(div().min_w_0().truncate().child(text.to_string()))
    };
    div()
        .flex()
        .flex_none()
        .gap(px(APART))
        .px(px(APART))
        .py(px(8.))
        .border_t_1()
        .border_color(look.line)
        .text_size(px(SMALL))
        .text_color(look.dim)
        .children(keys.iter().map(hint))
}

fn highlighted(item: &Item, look: &Look) -> StyledText {
    let style = HighlightStyle { color: Some(look.accent), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    let mut ranges: Vec<Range<usize>> = vec![];
    for (n, (at, c)) in item.title.char_indices().enumerate() {
        if item.matched.contains(&(n as u32)) {
            let end = at + c.len_utf8();
            match ranges.last_mut().filter(|r| r.end == at) {
                Some(last) => last.end = end,
                None => ranges.push(at..end),
            }
        }
    }
    StyledText::new(item.title.clone()).with_highlights(ranges.into_iter().map(|r| (r, style)))
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(open) = &self.window else { return div() };
        crate::trace("draw");
        let (input, results, shape) = (open.input.clone(), open.results.clone(), open.shape.clone());
        let (most, above) = (open.size, above(open.place));
        let look = Look::of(cx);
        // What the launcher asks can be read whatever is behind the window.
        let asks = self.page.as_ref().is_some_and(|p| p.asks()) && (self.awake() || self.page_below());
        let content = div()
            .id("panel")
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                this.pointer_moved(event, window, cx);
            }))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(RADIUS))
            .border_1()
            .border_color(look.border)
            .bg(if asks { look.solid } else { look.glass });
        let late = self.page_late(cx);
        let (old, count) = (self.answered != self.search, self.items.len());
        let what = match self.below {
            _ if self.awake() || self.page_below() => "page",
            _ if self.menu.is_some() => "menu",
            Below::Nothing => "prompt",
            Below::Home => "empty",
            Below::Results => "results",
        };
        if what == "page" {
            self.steady = None;
        }
        let (held, high) = (self.held(), self.high.clone());
        let trouble = if what == "empty" { self.trouble_line(&look, cx) } else { None };
        let content = match self.below {
            _ if self.awake() => content.child(self.page_view(window, cx)),
            _ if self.page_below() => content.child(self.bar(&input, true, &look)).child(self.page_view(window, cx)),
            _ if let Some(menu) = self.menu.take() => {
                let view = self.menu_view(&menu, self.shown(), window, cx);
                self.menu = Some(menu);
                content.child(self.bar(&input, true, &look)).child(view).children(late).children(self.foot(window, &look, cx))
            }
            Below::Results => content
                .child(self.bar(&input, true, &look))
                .child(self.list(&results, cx))
                .children(late)
                .children(self.foot(window, &look, cx)),
            // The last line has one above it, so there is only that one when nothing is in between, and none when the prompt is alone.
            _ if self.below == Below::Nothing || self.home_empty() => content
                .child(self.bar(&input, trouble.is_some() || self.steady.is_some(), &look))
                .children(trouble)
                .children(late)
                .children(self.foot(window, &look, cx)),
            _ => content
                .child(self.bar(&input, true, &look))
                .children(trouble)
                .children(self.search_title(&look))
                .child(self.home(cx))
                .children(late)
                .children(self.foot(window, &look, cx)),
        };
        div()
            .capture_key_down(cx.listener(|this, event, window, cx| {
                this.told(event, window, cx);
                this.page_rests(cx);
            }))
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .p(px(EDGE))
            .pt(above)
            .font_family(sans())
            .text_size(px(15.))
            .line_height(relative(1.45))
            .text_color(look.fg)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .w(most.width)
                    .max_h(most.height)
                    .when_some(held, |d, held| d.h(held))
                    .when(self.page_fills(), |d| d.h(most.height))
                    .child(
                        canvas(
                            move |panel, _, _| {
                                high.set(panel.size.height);
                                trace_panel(panel, what, count, old);
                                if let Some(shape) = &shape {
                                    shape.borrow_mut().set(panel, RADIUS * zoom());
                                }
                            },
                            |panel, _, window, _| shadow(panel, window),
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(content),
            )
    }
}

/// For the tests: what each frame shows, and how large it is in the pixels of a screen with the scale 1. "old": the results are those of the text
/// before.
fn trace_panel(panel: Bounds<Pixels>, what: &str, results: usize, old: bool) {
    let (width, height) = (f32::from(panel.size.width).round(), f32::from(panel.size.height).round());
    match what {
        "results" => crate::trace(&format!("panel {width}x{height} results {results}{}", if old { " old" } else { "" })),
        _ => crate::trace(&format!("panel {width}x{height} {what}")),
    }
}

/// The shadow, only around the panel. GPUI draws shadows below the whole box too, where they would darken the glass.
fn shadow(panel: Bounds<Pixels>, window: &mut Window) {
    let size = window.viewport_size();
    let cast = [BoxShadow {
        color: black().opacity(0.5),
        offset: point(px(0.), px(16.)),
        blur_radius: px(20.),
        spread_radius: px(0.),
        inset: false,
    }];
    // In whole pixels of the screen, so that no pixel is left out or painted twice.
    let scale = window.scale_factor();
    let whole = |v: Pixels| (f32::from(v) * scale).round();
    let mut part = |left: f32, top: f32, right: f32, bottom: f32| {
        let at = |v: f32| gpui_kit::px(v / scale);
        let bounds = Bounds::from_corners(point(at(left + 0.1), at(top + 0.1)), point(at(right - 0.1), at(bottom - 0.1)));
        window.with_content_mask(Some(ContentMask { bounds }), |w| w.paint_drop_shadows(panel, Corners::all(px(RADIUS)), &cast));
    };
    let (width, height) = (whole(size.width), whole(size.height));
    let (left, top, right, bottom) = (whole(panel.left()), whole(panel.top()), whole(panel.right()), whole(panel.bottom()));
    let radius = (RADIUS * zoom() * scale).ceil();
    part(0., 0., width, top);
    part(0., bottom, width, height);
    part(0., top + radius, left, bottom - radius);
    part(right, top + radius, width, bottom - radius);
    // Beside the round corners, one line of pixels at a time.
    for y in 0..radius as i32 {
        let y = y as f32;
        let up = radius - y - 0.5;
        let inset = (radius - (radius * radius - up * up).sqrt()).round();
        for line in [top + y, bottom - y - 1.] {
            part(0., line, left + inset, line + 1.);
            part(right - inset, line, width, line + 1.);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn hints_leave_when_there_is_no_room() {
        let keys = [("↑", 100.), ("↓", 80.), ("help", 150.), ("Esc", 60.)];
        let some = |room| fit(&keys, room, 10.).into_iter().map(|i| keys[i].0).collect::<Vec<_>>();
        assert_eq!(some(420.), ["↑", "↓", "help", "Esc"]);
        assert_eq!(some(419.), ["↑", "help", "Esc"]);
        assert_eq!(some(329.), ["help", "Esc"]);
        assert_eq!((some(219.), some(10.)), (vec!["Esc"], vec!["Esc"]));
        assert_eq!(fit(&[], 100., 10.), [0; 0]);
        // A shorter one further back doesn't take the place of one that says more.
        assert_eq!(fit(&[("Enter", 50.), ("Tab", 300.), ("→", 20.), ("Esc", 50.)], 200., 10.), [0, 3]);
    }
}
