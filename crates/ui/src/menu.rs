//! What else can be done with a result: the right arrow key at the end of the line, or the right mouse button, lists it.
use crate::look::{Look, px};
use crate::panel::{Panel, ROW};
use gpui_kit::{prelude::*, *};
use launcher_core::{Action, Item, Kind};

pub struct Menu {
    item: Item,
    /// 0 is what Enter does without the menu.
    at: usize,
    scroll: ScrollHandle,
}

impl Panel {
    /// False when there is nothing but what Enter does anyway.
    pub fn open_menu(&mut self, item: Item, cx: &mut Context<Self>) -> bool {
        if item.more.is_empty() || self.sent {
            return false;
        }
        self.menu = Some(Menu { item, at: 0, scroll: ScrollHandle::new() });
        cx.notify();
        true
    }

    /// True when the key was for the menu. Any other key closes it.
    pub fn menu_key(&mut self, m: Modifiers, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(menu) = &mut self.menu else { return false };
        let n = menu.item.more.len() + 1;
        match (m.control, m.shift, key) {
            (false, false, "down") | (true, false, "n") | (false, false, "tab") => menu.at = (menu.at + 1) % n,
            (false, false, "up") | (true, false, "p") | (false, true, "tab") => menu.at = (menu.at + n - 1) % n,
            (false, false, "left" | "escape") => self.menu = None,
            (false, _, "enter") => {
                let at = menu.at;
                self.menu_do(at, window, cx)
            }
            _ => {
                self.menu = None;
                return false;
            }
        }
        if let Some(menu) = &self.menu {
            menu.scroll.scroll_to_item(menu.at);
        }
        true
    }

    fn menu_do(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            self.activate(menu.item, at, window, cx);
        }
    }

    pub fn menu_view(&self, menu: &Menu, rows: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let look = Look::of(cx);
        let first = match menu.item.action {
            Action::Run(_) if menu.item.kind == Kind::Answer => "Keep in log",
            Action::Run(_) => "Run",
            Action::Activate(_) => "Open",
            Action::Fill(_) => "Put into the prompt",
            Action::Copy(_) => "Copy",
        };
        let names = std::iter::once(first.to_string()).chain(menu.item.more.iter().map(|(name, _)| name.clone()));
        let row = |(i, name): (usize, String)| {
            div()
                .id(("do", i))
                .role(Role::MenuItem)
                .aria_label(name.clone())
                .aria_selected(menu.at == i)
                .flex_none()
                .h(px(38.))
                .flex()
                .items_center()
                .pl(px(54.))
                .pr(px(10.))
                .rounded(px(10.))
                .cursor_pointer()
                .when(menu.at == i, |r| r.bg(look.surface))
                .child(div().min_w_0().truncate().child(name))
                .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                    if this.pointer_moved(event, window, cx)
                        && let Some(menu) = &mut this.menu
                        && menu.at != i
                    {
                        menu.at = i;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.menu_do(i, window, cx)))
        };
        let names: Vec<_> = names.enumerate().map(row).collect();
        let title = div().flex_none().h(px(ROW)).flex().items_center().gap(px(12.)).px(px(10.));
        let title = title.child(self.tile(&menu.item, 32., 8., look.surface, window, cx)).child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_baseline()
                .gap(px(10.))
                .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(menu.item.title.clone()))
                .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).text_color(look.dim).child(menu.item.subtitle.clone())),
        );
        let list = div().id("menu").role(Role::Menu).aria_label(menu.item.title.clone()).max_h(px(rows.max(2) as f32 * ROW - ROW));
        let list = list.overflow_y_scroll().track_scroll(&menu.scroll).flex().flex_col().children(names);
        div().flex_none().px(px(8.)).pt(px(10.)).pb(px(18.)).child(title).child(list).into_any_element()
    }
}
