//! While a dialog for files is open, the window is hidden, but only to make room for it. The providers don't hear of that: a page that ends when the
//! window hides would be gone when the answer comes.

#[derive(Default)]
pub struct Dialog {
    /// How many are open. One that nobody has answered stays, and the user may ask for the next.
    open: usize,
    /// The window is hidden for one, or about to be. The engine still counts it as visible.
    hid: bool,
}

impl Dialog {
    /// One opens now. Is there a window to hide?
    pub fn opens(&mut self, window: bool) {
        self.open += 1;
        self.hid |= window;
    }
    pub fn ends(&mut self) {
        self.open = self.open.saturating_sub(1);
    }
    /// The window hides. Shall the engine hear of it? Not if a dialog does that, but if the user shows the window and hides it again, although the
    /// dialog never came to an end.
    pub fn tell_hidden(&self) -> bool {
        !self.hid
    }
    /// The window is there. Shall the engine hear of it, or does it count as visible anyway?
    pub fn tell_shown(&mut self) -> bool {
        !std::mem::take(&mut self.hid)
    }
    /// The window won't come back for the answer. Shall the engine hear now that it is hidden?
    pub fn left(&mut self, window: bool) -> bool {
        self.open == 0 && std::mem::take(&mut self.hid) && !window
    }
    /// The program ends, whatever is still open.
    pub fn over(&mut self, window: bool) -> bool {
        self.open = 0;
        self.left(window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_hears_once_that_the_window_is_hidden() {
        let mut d = Dialog::default();
        assert!(d.tell_shown() && d.tell_hidden(), "without a dialog nothing is different");
        // The window comes back with the answer, and is hidden later.
        d.opens(true);
        assert!(!d.tell_hidden() && !d.left(false), "the dialog is still open");
        d.ends();
        assert!(!d.tell_shown() && d.tell_hidden() && !d.left(false));
        // It doesn't come back.
        d.opens(true);
        assert!(!d.tell_hidden());
        d.ends();
        assert!(d.left(false) && !d.left(false) && d.tell_shown());
    }

    #[test]
    fn one_that_never_ends_doesnt_keep_it_visible() {
        let mut d = Dialog::default();
        d.opens(true);
        assert!(!d.tell_hidden() && !d.tell_shown(), "hidden for the dialog, and shown by the user");
        assert!(d.tell_hidden(), "the user hides it");
        d.opens(false); // The window was hidden before the dialog came.
        assert!(!d.left(false) && d.tell_shown() && d.tell_hidden());
        d.opens(true);
        assert!(!d.tell_hidden() && d.over(false) && !d.over(false), "the program ends");
    }

    #[test]
    fn the_answer_may_come_before_the_window_has_hidden() {
        let mut d = Dialog::default();
        d.opens(true);
        d.ends();
        assert!(!d.left(true), "nobody waits any more, and the window still hides");
        assert!(d.tell_hidden(), "so that counts");
    }
}
