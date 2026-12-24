//! A plugin's page, which takes the place of the prompt and the log until it is closed. Only what panel.rs needs from it for now.
#![allow(dead_code)]
use crate::panel::Panel;
use gpui_kit::*;
use launcher_core::Event;

pub struct Open {}

impl Panel {
    /// `Event::Page`, `Event::Card` and `Event::ClosePage`.
    pub fn page_changed(&mut self, _: Event, _: Option<&mut Window>, _: &mut Context<Self>) {}

    /// In a new window: gives the page the keyboard.
    pub fn page_focus(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    /// True when the key was used. All others go to the text field with the focus.
    pub fn page_key(&mut self, _: &Keystroke, _: &mut Window, _: &mut Context<Self>) -> bool {
        false
    }

    pub fn page_view(&mut self, _: &mut Window, _: &mut Context<Self>) -> AnyElement {
        div().into_any_element()
    }
}
