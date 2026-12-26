//! Which keys press something on a page. Such a key counts once, however long it is held down, and only for what somebody can see.
use crate::panel::Panel;
use gpui_kit::Keystroke;

impl Panel {
    /// Whether this key does something on the page that has the keyboard, instead of typing or moving. Enter isn't asked about here: it always does.
    pub fn page_presses(&self, key: &Keystroke) -> bool {
        // One step back for each time it is pressed: from a form to its list, from there to the prompt, and then out of the window.
        if key.key == "escape" {
            return true;
        }
        // A field gets what is typed, and a page with every key gets each of them as often as it comes: games need that.
        if !self.awake() || !self.page_is_pressed() {
            return false;
        }
        let name = if key.modifiers.control { format!("ctrl-{}", key.key) } else { key.key.clone() };
        let arrow = matches!(key.key.as_str(), "up" | "down" | "left" | "right" | "pageup" | "pagedown");
        let named = || self.page.as_ref().is_some_and(|open| open.state.page.keys.iter().any(|k| k.0.eq_ignore_ascii_case(&name)));
        key.key == "space" || !arrow && !key.modifiers.shift && named()
    }

    /// A key is held down. As long as it is, nobody has begun to read a question of the launcher.
    pub fn page_still_typing(&mut self) {
        if let Some(open) = &mut self.page {
            open.state.still_typing();
        }
    }

    /// Whether this Enter or space, which came before the window was on the screen, would press what has the focus. Nobody can have seen what that is.
    pub fn page_unseen(&self, key: &Keystroke) -> bool {
        let Some(open) = &self.page else { return false };
        let Some(typing) = open.state.focus.map(|stop| open.state.typing(stop)) else { return false };
        match key.key.as_str() {
            // In a field with more than one line it is a new line.
            "enter" => typing != Some(true) || key.modifiers.control,
            "space" => typing.is_none(),
            _ => false,
        }
    }
}
