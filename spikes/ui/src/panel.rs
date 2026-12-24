//! What is inside the window: the prompt, the card, the log, and a row of buttons that open menus.

use crate::{
    args::{Args, Bench},
    card::Card,
    event,
    log_view::{ACCENT, Entry},
    stats,
};
use gpui_kit::{
    component::{
        ActiveTheme as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        input::{Input, InputEvent, InputState},
        menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
        popover::Popover,
        scroll::ScrollableElement as _,
    },
    popup::{PopupAnchor, PopupConstraintAdjustment, PopupGravity, PopupOptions},
    prelude::*,
    *,
};
use std::{cell::RefCell, rc::Rc, time::Instant};

pub const WIDTH: f32 = 840.;
pub const HEIGHT: f32 = 620.;

actions!(launcher, [Dismiss]);

/// Frame times, written by the frame clock and by a probe around the drawing of the log.
#[derive(Default)]
pub struct Frames {
    /// When each frame started, on the compositor's clock.
    pub ticks: Vec<u64>,
    /// When each frame was drawn, for benches driven by outside events.
    pub draws: Vec<u64>,
    /// Render, layout and paint of the log, in milliseconds.
    pub draw_ms: Vec<f64>,
    started: Option<Instant>,
}

pub struct LogView {
    entries: Rc<Vec<Entry>>,
    frames: Rc<RefCell<Frames>>,
    pub list: ListState,
}

impl Render for LogView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let entries = self.entries.clone();
        let mut frames = self.frames.borrow_mut();
        frames.started = Some(Instant::now());
        frames.draws.push(stats::now_ns());
        drop(frames);
        let frames = self.frames.clone();
        div()
            .id("log")
            .size_full()
            .relative()
            .child(list(self.list.clone(), move |i, _, cx| entries[i].render(cx).into_any_element()).size_full())
            .vertical_scrollbar(&self.list)
            // Painted last, so it closes the time that `render` opened.
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, _, _| {
                        let mut frames = frames.borrow_mut();
                        if let Some(started) = frames.started.take() {
                            frames.draw_ms.push(started.elapsed().as_secs_f64() * 1e3);
                        }
                    },
                )
                .absolute()
                .size_0(),
            )
    }
}

pub struct Panel {
    pub args: Rc<Args>,
    pub input: Entity<InputState>,
    pub log: Entity<LogView>,
    pub card: Option<Entity<Card>>,
    pub frames: Rc<RefCell<Frames>>,
    menu_bounds: Rc<RefCell<Bounds<Pixels>>>,
    /// The native popup, and the hook that sends it the keys the panel gets.
    popup: Option<(WindowHandle<Popup>, Subscription)>,
    typed: Vec<SharedString>,
    down: bool,
    last_tick: Option<Instant>,
    _input: Subscription,
}

impl Panel {
    pub fn new(args: &Rc<Args>, entries: Rc<Vec<Entry>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("App, command or sum"));
        let subscription = cx.subscribe_in(&input, window, |this, input, change: &InputEvent, window, cx| match change {
            InputEvent::Change => {
                let state = input.read(cx);
                event(&this.args, &format!("input {:?} composing={}", state.value(), state.is_composing()));
            }
            InputEvent::PressEnter { .. } => {
                let value = input.read(cx).value();
                event(&this.args, &format!("enter {value:?}"));
                this.typed.push(value);
                input.update(cx, |input, cx| input.set_value("", window, cx));
                cx.notify();
            }
            InputEvent::Focus => event(&this.args, "prompt focused"),
            InputEvent::Blur => event(&this.args, "prompt blurred"),
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        let list = ListState::new(entries.len(), ListAlignment::Top, px(300.));
        let frames: Rc<RefCell<Frames>> = Rc::default();
        let log = cx.new(|_| LogView { entries, frames: frames.clone(), list });
        let card = args.card.and_then(|_| Card::open(args, window, cx).map_err(|error| eprintln!("card: {error:#}")).ok());
        Self {
            args: args.clone(),
            input,
            log,
            card,
            frames,
            menu_bounds: Rc::default(),
            popup: None,
            typed: Vec::new(),
            down: true,
            last_tick: None,
            _input: subscription,
        }
    }

    /// Runs once per screen refresh while a bench needs it.
    pub fn tick(this: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let again = this.clone();
        window.on_next_frame(move |window, cx| {
            again.update(cx, |panel, cx| panel.step(cx));
            Self::tick(&again, window, cx);
        });
        let _ = cx;
    }

    fn step(&mut self, cx: &mut Context<Self>) {
        self.frames.borrow_mut().ticks.push(stats::now_ns());
        let now = Instant::now();
        let elapsed = self.last_tick.replace(now).map_or(0., |last| (now - last).as_secs_f32());
        if self.args.bench == Bench::Scroll {
            // Down for a while, then back up, at a fixed speed whatever the frame rate.
            let distance = self.args.speed * elapsed.min(0.1);
            self.log.update(cx, |log, cx| {
                let top = log.list.logical_scroll_top().item_ix;
                if top + 60 > log.entries.len() {
                    self.down = false;
                } else if top < 5 {
                    self.down = true;
                }
                log.list.scroll_by(px(if self.down { distance } else { -distance }));
                cx.notify();
            });
        }
    }

    fn open_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((popup, _)) = self.popup.take() {
            let closed = popup.update(cx, |_, window, _| window.remove_window()).is_ok();
            event(&self.args, &format!("native popup closed={closed}"));
            if closed {
                return;
            }
        }
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.), px(0.)), size: size(px(320.), px(560.)) })),
            titlebar: None,
            window_background: WindowBackgroundAppearance::Transparent,
            kind: WindowKind::AnchoredPopup(PopupOptions {
                parent: window.window_handle(),
                anchor_rect: *self.menu_bounds.borrow(),
                anchor: PopupAnchor::BottomLeft,
                gravity: PopupGravity::BottomRight,
                constraint_adjustment: PopupConstraintAdjustment::FLIP_Y
                    | PopupConstraintAdjustment::SLIDE_X
                    | PopupConstraintAdjustment::SLIDE_Y,
                offset: point(px(0.), px(6.)),
                grab: true,
            }),
            ..Default::default()
        };
        let args = self.args.clone();
        let opened = cx.open_window(options, move |window, cx| {
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            cx.new(|_| Popup { args, focus, at: 0 })
        });
        cx.spawn(async move |this, cx| match opened.await {
            Ok(popup) => {
                let _ = this.update(cx, |this, cx| {
                    event(&this.args, "native popup opened");
                    // The compositor leaves the keyboard with the panel, so the panel passes keys on.
                    let keys = cx.intercept_keystrokes(move |key, _, cx| {
                        // An error means the popup is gone, and the key is for the panel again.
                        if popup.update(cx, |popup, window, cx| popup.key(&key.keystroke, window, cx)).is_ok() {
                            cx.stop_propagation();
                        }
                    });
                    this.popup = Some((popup, keys));
                });
            }
            Err(error) => eprintln!("native popup: {error:#}"),
        })
        .detach();
    }

    fn buttons(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let menu_args = self.args.clone();
        let popover_args = self.args.clone();
        let bounds = self.menu_bounds.clone();
        let _ = window;
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                Button::new("menu")
                    .ghost()
                    .small()
                    .label("Menu")
                    .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| long_menu(menu, &menu_args)),
            )
            .child(
                Popover::new("big")
                    .anchor(Anchor::BottomLeft)
                    .trigger(Button::new("popover").ghost().small().label("Popover"))
                    .on_open_change(move |open, _, _| event(&popover_args, &format!("popover open={open}")))
                    .content(|_, _, cx| {
                        // Taller and wider than the panel, on purpose.
                        div()
                            .w(px(900.))
                            .h(px(680.))
                            .flex()
                            .flex_col()
                            .justify_between()
                            .child("Top of a popover of 900 x 680")
                            .child(div().text_color(cx.theme().muted_foreground).child("Bottom of the popover"))
                    }),
            )
            .child(
                div()
                    .relative()
                    .child(Button::new("native").ghost().small().label("Native popup"))
                    .child(canvas(move |b, _, _| *bounds.borrow_mut() = b, |_, _, _, _| {}).absolute().inset_0().size_full())
                    // On the press, not the click: a popup grab needs the button held.
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.open_popup(window, cx))),
            )
    }
}

fn long_menu(mut menu: PopupMenu, args: &Rc<Args>) -> PopupMenu {
    for i in 1..=24 {
        let args = args.clone();
        menu =
            menu.item(PopupMenuItem::new(format!("Menu item {i}")).on_click(move |_, _, _| event(&args, &format!("menu item {i} chosen"))));
    }
    menu
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let args = self.args.clone();
        let context_args = self.args.clone();
        let (dim, border, mono) = (cx.theme().muted_foreground, cx.theme().border, cx.theme().mono_font_family.clone());
        let hint = move |key: &'static str, text: &'static str| {
            div().flex().gap(px(5.)).child(div().text_color(rgb(0xfbf1c7)).child(key)).child(text)
        };
        div()
            .id("panel")
            .key_context("Launcher")
            .on_action(cx.listener(move |this, _: &Dismiss, window, cx| {
                event(&args, "escape");
                if this.args.bench == Bench::None {
                    window.remove_window();
                    cx.quit();
                }
            }))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.))
                    .px(px(18.))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(border)
                    .font_family(mono)
                    .child(div().text_size(px(24.)).text_color(rgb(ACCENT)).child("›"))
                    .child(div().flex_1().child(Input::new(&self.input).appearance(false).h(px(48.)).text_size(px(21.)))),
            )
            .children(self.card.clone().map(|card| div().flex_none().p(px(18.)).child(card)))
            .children(self.typed.last().map(|typed| Entry::typed(typed.clone()).render(cx)))
            .child(
                div()
                    .id("body")
                    .flex_1()
                    .min_h_0()
                    .child(AnyView::from(self.log.clone()).cached(StyleRefinement::default().size_full()))
                    .context_menu(move |menu, _, _| long_menu(menu, &context_args)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .px(px(18.))
                    .py(px(6.))
                    .border_t_1()
                    .border_color(border)
                    .text_size(px(13.))
                    .text_color(dim)
                    .child(
                        div()
                            .flex()
                            .gap(px(18.))
                            .child(hint("↑", "last command"))
                            .child(hint("help", "everything you can type"))
                            .child(hint("Esc", "close")),
                    )
                    .child(self.buttons(window, cx)),
            )
    }
}

/// The answer for standard GPUI when a menu must be larger than the panel: a real `xdg_popup`.
pub struct Popup {
    args: Rc<Args>,
    focus: FocusHandle,
    at: usize,
}

impl Popup {
    fn key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        event(&self.args, &format!("native popup key {}", key.key));
        match key.key.as_str() {
            "escape" => window.remove_window(),
            "enter" => {
                event(&self.args, &format!("native popup item {} chosen", self.at));
                window.remove_window();
            }
            "down" => self.at = (self.at + 1).min(15),
            "up" => self.at = self.at.saturating_sub(1),
            _ => {}
        }
        cx.notify();
    }
}

impl Render for Popup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("popup")
            .track_focus(&self.focus)
            .size_full()
            .p(px(8.))
            .rounded(px(12.))
            .border_1()
            .border_color(cx.theme().border)
            .bg(rgb(0x1d2021))
            .text_color(cx.theme().foreground)
            .children((0..16).map(|i| {
                div()
                    .id(i)
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .when(i == self.at, |row| row.bg(rgb(0x3c3836)))
                    .hover(|row| row.bg(rgb(0x504945)))
                    .on_click(cx.listener(move |this, _, window, _| {
                        event(&this.args, &format!("native popup item {i} chosen"));
                        window.remove_window();
                    }))
                    .child(format!("Native item {i}"))
            }))
    }
}
