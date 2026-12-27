//! What a key does: `Panel::key` gets each one before the prompt does, and says which are ours. Those that need results wait here for them.
//! What a click does is where the thing to click on is drawn. The keys of a plugin's page are in `page.rs`, those of the menu in `menu.rs`.
use super::{Came, Panel, careful};
use crate::examples::{self, Did};
use crate::log::items;
use crate::wanted::is_there;
use gpui_kit::{prelude::*, *};
use launcher_core::find::is_search;
use launcher_core::{Action, Activation, Item, Kind, Source, State};
use std::time::Duration;

/// A key that is about the results waits for them this long.
const LONGEST: Duration = Duration::from_millis(500);

/// What is known about the text in the prompt when a key comes.
#[derive(Clone, Copy, Default)]
struct Prompt {
    /// It begins with `$`, so it is run as it stands.
    shell: bool,
    /// Results for it have come. Until `all` is true, the first one may still give way to a better one.
    some: bool,
    /// All quick providers have answered, or have had their time.
    all: bool,
    /// The user has chosen one of the results, so that one stays.
    picked: bool,
    /// It came from the history, where the arrow keys go on.
    recalled: bool,
}

/// Whether enough providers have answered for this key, or it has to wait (`Panel::wait`). They answer one after the other, and each may bring a
/// better first result: Enter would start something else now than a moment later. Which result comes first by itself, `first` in panel.rs decides.
fn answered_enough(key: &str, control: bool, prompt: Prompt) -> bool {
    let Prompt { shell, some, all, picked, recalled } = prompt;
    match key {
        "enter" => shell || all || some && picked,
        "tab" => all || some && picked,
        "up" | "down" => some || recalled,
        "n" | "p" if control => some || recalled,
        "pageup" | "pagedown" => some,
        _ => true,
    }
}

/// Whether the key belongs to a sign that takes more than one, after a dead key or with Compose. It types, and presses nothing.
fn of_a_sign(key: &Keystroke) -> bool {
    match (&key.key_char, key.key.as_str()) {
        // Before the last one there is nothing to type yet.
        (None, name) => key.is_ime_in_progress() && (name == "space" || name.chars().count() == 1),
        (Some(typed), "space") => typed != " ",
        (Some(typed), "enter") => !matches!(typed.as_str(), "\n" | "\r"),
        (Some(typed), _) => typed.chars().count() > 1,
    }
}

/// A key that is held down comes again and again. GPUI knows that, but tells it only to the listeners of the window (`Panel::told`), which come after the
/// place where a key can still be kept from the prompt (`Panel::key`). So a key that presses something is taken there, and does it here.
#[derive(Default)]
pub(super) struct Asked {
    /// Taken by `key` just now.
    key: Option<Keystroke>,
    /// The one that comes now has been looked at: it is for the text field with the focus.
    pass: bool,
}

impl Panel {
    /// Every key, before the prompt gets it. True when it isn't for the prompt.
    pub(super) fn key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.asked.key = None;
        if self.asked.pass || self.window.as_ref().is_none_or(|w| w.handle != window.window_handle()) {
            return false;
        }
        // One that goes on to the next window too: there it counts as pressed.
        if self.presses(key) || self.is_before(window) {
            self.asked.key = Some(key.clone());
            return true;
        }
        self.act(key, window, cx)
    }

    /// Right after `key`, the same key once more with the word whether it is held down. That one does nothing.
    pub(super) fn told(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.is_held {
            self.page_still_typing();
        }
        let taken = self.asked.key.take().filter(|key| !event.is_held && *key == event.keystroke);
        // An input method has the keys while somebody types into the prompt. A held one comes from it as let go and pressed, again and again.
        let same = || !self.awake() && self.wayland.as_ref().is_some_and(|w| w.pressed_again());
        if let Some(key) = taken.filter(|_| !same())
            && !self.act(&key, window, cx)
        {
            let me = cx.weak_entity();
            window.defer(cx, move |window, cx| Self::pass(&me, key, window, cx));
        }
    }

    /// Gives the key to the text field with the focus, without asking again what else it might do.
    fn pass(me: &WeakEntity<Self>, key: Keystroke, window: &mut Window, cx: &mut App) {
        let pass = |on, cx: &mut App| drop(me.update(cx, |this, _| this.asked.pass = on));
        pass(true, cx);
        window.dispatch_keystroke(key, cx);
        pass(false, cx);
    }

    /// Whether this key starts, sends, chooses or deletes something, so that it takes a finger that comes down. Keys that type or move may be held.
    fn presses(&self, key: &Keystroke) -> bool {
        if key.modifiers.alt || key.modifiers.function {
            return false; // We have none with these.
        }
        match key.key.as_str() {
            "enter" => true,
            "delete" if !self.awake() => self.entry.is_some(), // The next entry is chosen then.
            _ => self.page_presses(key),
        }
    }

    /// The launcher was hidden and shown again, and this window was busy meanwhile and still has the keyboard: keys are for the next one.
    fn is_before(&self, window: &Window) -> bool {
        let now = self.wanted.now();
        self.window.as_ref().is_some_and(|w| w.handle == window.window_handle() && now > w.turn) && is_there(now)
    }

    /// Does what the key is for. True when it was ours.
    fn act(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(open) = &mut self.window {
            open.pointing = false;
        }
        let Some(open) = self.window.as_ref().filter(|w| w.handle == window.window_handle()) else { return false };
        if !self.blind && self.is_before(window) {
            crate::trace_key("the window before", key);
            self.earlier.push((self.wanted.now(), Came::Key(key.clone())));
            return true;
        }
        if !self.blind {
            crate::trace_key("the window", key);
        }
        #[cfg(debug_assertions)]
        if key.key == "f12" && !self.slow.is_zero() {
            crate::trace("held back");
            std::thread::sleep(self.slow);
        }
        // None counts for a text that nobody can have read yet.
        if key.key == "enter" && self.unread() {
            return true;
        }
        if of_a_sign(key) && (key.key == "enter" || self.awake() && self.page_is_pressed()) {
            return true;
        }
        if self.awake() {
            return self.page_key(key, window, cx);
        }
        let field = open.input.clone();
        let input = field.read(cx);
        if input.is_composing() {
            return false;
        }
        let selection = !input.selected_value().is_empty();
        let at_end = !selection && input.cursor() == input.value().len();
        let mut m = key.modifiers;
        if m.alt || m.function {
            return false;
        }
        let text = self.text.trim();
        let pending = self.searches.pending;
        let prompt = Prompt {
            shell: text.starts_with('$'),
            some: !pending && (self.whole || self.answered == self.search),
            all: !pending && self.whole,
            picked: self.picked,
            recalled: self.recalled.is_some(),
        };
        let enough = text.is_empty() || answered_enough(&key.key, m.control, prompt);
        if (!enough || !self.waiting.is_empty()) && key.key != "escape" {
            self.wait(key, window, cx);
            return true;
        }
        self.waiting.clear();
        if self.page_late_key(key, window, cx) {
            return true;
        }
        // The key that opens the launcher may still be held. We have no shortcuts with it, so a letter is a letter.
        let letter = (key.key.chars().count() == 1).then(|| if m.shift { key.key.to_uppercase() } else { key.key.clone() });
        if std::mem::take(&mut m.platform)
            && !m.control
            && let Some(typed) = key.key_char.clone().or(letter)
        {
            let text = field.update(cx, |input, cx| {
                input.insert(typed, window, cx);
                input.value().to_string()
            });
            self.recalled = None;
            self.changed(text, cx);
            return true;
        }
        if self.menu_key(m, &key.key, window, cx) {
            cx.notify();
            return true;
        }
        // From the last line above the log, Down goes on to the log.
        let above = self.status.is_chosen();
        if above && !m.control && !m.shift && self.status_key(&key.key, window, cx) {
            cx.notify();
            return true;
        }
        if self.entry.is_some() && !matches!(key.key.as_str(), "pageup" | "pagedown") {
            if self.entry_key(m, &key.key, window, cx) {
                cx.notify();
                return true;
            }
            self.entry = None;
        }
        if let Some(at) = self.example.filter(|_| !m.control && !m.shift) {
            let all = self.examples();
            match examples::key(at, all.len(), &key.key) {
                Did::Pass => {}
                Did::Choose(to) => {
                    self.example = to;
                    cx.notify();
                    return true;
                }
                Did::Take => {
                    self.take_example(&all[at].0, window, cx);
                    return true;
                }
            }
        }
        self.example = None;
        let searching = self.searching();
        let list = !self.text.trim().is_empty() && self.recalled.is_none() && !searching;
        match (m.control, m.shift, key.key.as_str()) {
            (false, _, "enter") if !searching => self.enter(window, cx),
            (false, _, "enter") | (false, false, "down") | (true, false, "n") if searching => self.choose_entry(0, cx),
            (false, false, "up" | "tab") | (true, false, "p") if searching => {}
            (false, false, "escape") if self.pin.is_some() => self.pin = None,
            (false, false, "escape") if !self.text.is_empty() => {
                self.recalled = None;
                self.fill("", window, cx)
            }
            (false, false, "escape") if self.search_end() => {}
            (false, false, "escape") => self.hide(window, cx),
            (false, false, "up") | (true, false, "p") if list => self.step(false, !m.control, cx),
            (false, false, "down") | (true, false, "n") if list => self.step(true, !m.control, cx),
            (false, false, "down") if self.text.trim().is_empty() && self.found().is_none() && self.folded() => self.unfold(cx),
            // Right below the prompt.
            (false, false, "down") if self.text.is_empty() && self.recalled.is_none() && self.show_told(cx) => {}
            (false, false, "down")
                if self.text.is_empty() && self.recalled.is_none() && !above && self.found().is_none() && self.status.step(true) =>
            {
                self.pin = None
            }
            (false, false, "down")
                if self.text.is_empty() && self.recalled.is_none() && self.shortened() && !self.log.entries.is_empty() =>
            {
                self.show_all(cx);
                self.choose_entry(0, cx)
            }
            (false, false, "down") if self.text.is_empty() && self.recalled.is_none() && !self.listed().entries.is_empty() => {
                self.choose_entry(0, cx)
            }
            (false, false, "down") if self.text.is_empty() && self.recalled.is_none() && !self.examples().is_empty() => {
                (self.pin, self.example) = (None, Some(0));
            }
            (false, false, "up") | (true, false, "p") => self.recall(true, window, cx),
            (false, false, "down") | (true, false, "n") => self.recall(false, window, cx),
            (false, false, "pageup" | "pagedown") if !self.text.is_empty() && !searching => self.step_far(key.key == "pagedown", cx),
            (false, false, "pageup" | "pagedown") => {
                let page = self.listed().list.viewport_bounds().size.height * 0.85;
                let log = self.listed_mut();
                log.follow = None;
                log.list.scroll_by(if key.key == "pageup" { -page } else { page });
            }
            (false, _, "tab") if self.text.trim().is_empty() => self.next_pin(!m.shift),
            (false, false, "left" | "right") if self.pin.is_some() => self.next_pin(key.key == "right"),
            (false, false, "right") if list && at_end => {
                let chosen = self.selected.and_then(|i| self.items.get(i)).cloned();
                return chosen.is_some_and(|item| self.open_menu(item, cx));
            }
            (false, false, "tab") => {
                let chosen = self.selected.and_then(|i| self.items.get(i));
                if let Some(item) = chosen.filter(|item| self.answered == self.search && item.kind != Kind::Web) {
                    let text = match &item.action {
                        Action::Run(line) | Action::Fill(line) => line.clone(),
                        _ => item.title.clone(),
                    };
                    self.recalled = None;
                    self.fill(&text, window, cx);
                }
            }
            (true, false, "c") if !selection => {
                if let Some(id) = self.stops() {
                    let engine = self.engine.clone();
                    cx.background_executor().spawn(async move { engine.stop(id) }).detach();
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Keys while an entry is chosen. False: back to the prompt, which the key is for.
    fn entry_key(&mut self, m: Modifiers, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((id, item)) = self.entry else { return false };
        let Ok(at) = self.listed().find(id) else { return false };
        let entry = &self.listed().entries[at];
        match (m.control, m.shift, key) {
            // The last one that is there, but not the last one of all.
            (false, false, "down") if self.shortened() && at + 1 == self.listed().entries.len() => {
                if !self.show_told(cx) {
                    self.show_all(cx);
                    self.choose_entry(self.log.find(id).map_or_else(|next| next, |at| at + 1), cx)
                }
            }
            (false, false, "down") => self.choose_entry(at + 1, cx),
            (false, false, "up") if at > 0 => self.choose_entry(at - 1, cx),
            (false, false, "up") => {
                self.entry = None;
                if self.found().is_none() {
                    self.status.step(false);
                }
            }
            (false, false, "escape") => self.entry = None,
            (false, _, "enter") => match item.and_then(|n| items(entry).nth(n)).cloned() {
                Some(item) => self.activate(item, 0, window, cx),
                // The text of a notification comes from strangers.
                None if matches!(entry.source, Source::App { .. }) => {}
                None => self.fill(&entry.input.clone(), window, cx),
            },
            (false, _, "tab") => {
                let n = items(entry).count();
                if n > 0 {
                    let to = match item {
                        Some(i) => (i + if m.shift { n - 1 } else { 1 }) % n,
                        None if m.shift => n - 1,
                        None => 0,
                    };
                    self.entry = Some((id, Some(to)));
                    self.listed_mut().reveal(at, Some(to));
                }
            }
            (false, false, "delete") => {
                let engine = self.engine.clone();
                cx.background_executor().spawn(async move { engine.remove(id) }).detach();
            }
            (true, false, "c") if entry.state == State::Running => {
                let engine = self.engine.clone();
                cx.background_executor().spawn(async move { engine.stop(id) }).detach();
            }
            (true, false, "c") => self.copy_entry(id, cx),
            _ => return false,
        }
        true
    }

    /// Keeps a key until the results it is about have come, but not for ever.
    fn wait(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        self.waiting.push(Came::Key(key.clone()));
        if self.waiting.len() > 1 {
            return;
        }
        let search = self.search;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(LONGEST).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.search == search && (!this.whole || this.searches.pending) {
                    (this.whole, this.searches.pending) = (true, false);
                    this.go_on(window, cx);
                }
            });
        })
        .detach();
    }

    /// What has waited for results. A key in it may begin to wait for the next ones, and then so does the rest.
    pub fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for came in std::mem::take(&mut self.waiting) {
            match came {
                Came::Key(key) => self.caught(&key, window, cx),
                Came::Text(text) => self.put(text, window, cx),
            }
        }
    }

    /// A key that didn't come through the window.
    pub(super) fn caught(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        self.blind = true;
        self.catch(key, window, cx);
        self.blind = false;
    }

    fn catch(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        if self.awake() {
            // As if it had been typed into the window, once this one is drawn and can take it. By then a text may have closed the page.
            let (key, me) = (key.clone(), cx.weak_entity());
            return window.defer(cx, move |window, cx| {
                let done = me
                    .update(cx, |p, cx| match p.awake() {
                        true => p.page_unseen(&key) || p.act(&key, window, cx),
                        false => {
                            p.caught(&key, window, cx);
                            true
                        }
                    })
                    .unwrap_or(true);
                if !done {
                    Self::pass(&me, key, window, cx);
                }
            });
        }
        if self.window.is_none() || self.act(key, window, cx) {
            return;
        }
        let mut text = self.text.clone();
        match &key.key_char {
            _ if key.key == "backspace" => drop(text.pop()),
            Some(typed) if !key.modifiers.control && !key.modifiers.alt => text.push_str(typed),
            _ => return,
        }
        self.recalled = None;
        self.fill(&text, window, cx);
    }

    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.text.trim().is_empty() {
            if let Some(item) = self.pin.and_then(|i| self.apps().get(i)).cloned() {
                self.activate(item, 0, window, cx);
            }
            return;
        }
        // The launcher has put this text here, perhaps a question. Without its results nobody knows what it would do.
        if self.filled.is_some() && self.answered != self.search {
            return;
        }
        if let Some(row) = self.selected.filter(|_| self.answered == self.search)
            && self.items.get(row).is_some_and(careful)
            && !self.read(row)
        {
            return;
        }
        // Results of another text say nothing about this one. And a line that is run as it stands keeps the space it may start with, which
        // leaves it out of the history.
        let itself = |item: &Item| matches!(&item.action, Action::Run(line) if line.trim() == self.text.trim());
        // What was typed is sent to a search engine only by those who have chosen that row.
        let meant = |item: &Item| item.kind != Kind::Web || self.picked;
        let chosen = self.selected.and_then(|i| self.items.get(i));
        match chosen.filter(|item| self.answered == self.search && meant(item) && !itself(item)).cloned() {
            Some(item) if !self.text.trim_start().starts_with('$') => self.activate(item, 0, window, cx),
            // Its results are on the screen already.
            _ if is_search(&self.text) => self.choose_entry(0, cx),
            _ => {
                let (engine, line, token) = (self.engine.clone(), self.text.clone(), self.token());
                let (own, press) = (line.clone(), engine.press());
                let run = move || {
                    engine.submit_with(&own, Activation { token: token.and_then(|t| t()), press, outside: false });
                };
                cx.background_executor().spawn(async move { run() }).detach();
                self.ran(line, window, cx);
            }
        }
    }

    /// The next or the previous result, around the end. `arrow`: only the arrow keys get to the search of the web.
    fn step(&mut self, down: bool, arrow: bool, cx: &mut Context<Self>) {
        let row = self.items.iter().position(|i| i.kind == Kind::Web);
        // Until it can have been read, it is as if it weren't there.
        let web = arrow && row.is_some_and(|row| self.read(row));
        let open: Vec<usize> = (0..self.items.len()).filter(|i| web || self.items[*i].kind != Kind::Web).collect();
        let at = open.iter().position(|i| Some(*i) == self.selected);
        // It may also lie below what is shown. Then this key shows it, and the next one can choose it.
        let edge = if down { at.is_none_or(|at| at + 1 == open.len()) } else { at.is_none_or(|at| at == 0) };
        if arrow
            && edge
            && let Some(row) = row
            && self.drawn(row).is_none()
            && let Some(open) = &self.window
        {
            open.results.scroll_to_item(row, ScrollStrategy::Nearest);
            return cx.notify();
        }
        let to = match (at, down) {
            (Some(at), true) => (at + 1) % open.len(),
            (Some(at), false) => (at + open.len() - 1) % open.len(),
            (None, true) => 0,
            (None, false) => open.len().saturating_sub(1),
        };
        if let Some(to) = open.get(to) {
            self.choose(*to, cx);
        }
    }

    /// Goes as many results down or up as the list shows at once.
    fn step_far(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(last) = self.items.iter().rposition(|i| i.kind != Kind::Web) else { return };
        let (at, page) = (self.selected.unwrap_or(0), self.shown());
        self.choose(if down { (at + page).min(last) } else { at.saturating_sub(page) }, cx);
    }

    fn choose(&mut self, to: usize, cx: &mut Context<Self>) {
        (self.selected, self.picked) = (Some(to), true);
        if let Some(open) = &self.window {
            open.results.scroll_to_item(to, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn recall(&mut self, older: bool, window: &mut Window, cx: &mut Context<Self>) {
        let to = match (self.recalled, older) {
            (None, true) => Some(0),
            (None, false) | (Some(0), false) => None,
            (Some(i), true) => Some(i + 1),
            (Some(i), false) => Some(i - 1),
        };
        let to = to.map(|i| i.min(self.history.len().saturating_sub(1))).filter(|_| !self.history.is_empty());
        let text = to.map(|i| self.history[i].clone()).unwrap_or_default();
        self.fill(&text, window, cx);
        self.recalled = to;
    }

    fn next_pin(&mut self, right: bool) {
        let n = if self.folded() { 0 } else { self.apps().len() };
        self.pin = match self.pin {
            _ if n == 0 => None,
            None => Some(if right { 0 } else { n - 1 }),
            Some(i) => Some((i + if right { 1 } else { n - 1 }) % n),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::{Prompt, answered_enough, of_a_sign}; // Not everything: the toolkit has a `test` of its own.
    use gpui_kit::{Keystroke, Modifiers};

    #[test]
    fn keys_of_a_sign_are_told_from_those_that_press() {
        let is = |key: &str, typed: Option<&str>, modifiers| {
            of_a_sign(&Keystroke { modifiers, key: key.into(), key_char: typed.map(String::from) })
        };
        let none = Modifiers::default();
        for (key, typed) in [("space", " "), ("enter", "\n"), ("n", "n"), ("n", "т"), ("7", "7"), ("ntilde", "ñ"), ("+", "+")] {
            assert!(!is(key, Some(typed), none), "{key} types {typed}");
        }
        for (key, typed) in [("space", "~"), ("space", "\u{a0}"), ("enter", "x"), ("n", "two signs")] {
            assert!(is(key, Some(typed), none), "{key} ends {typed}");
        }
        assert!(is("space", None, none) && is("n", None, none) && is("n", None, Modifiers::shift()), "in the middle of one");
        for key in ["enter", "escape", "up", "f1", "delete", "print"] {
            assert!(!is(key, None, none), "{key} never types");
        }
        assert!(!is("space", None, Modifiers::control()) && !is("n", None, Modifiers::control()) && !is("n", None, Modifiers::super_key()));
    }

    #[test]
    fn enter_waits_until_the_first_result_stays_the_first() {
        let nothing = Prompt::default();
        let some = Prompt { some: true, ..nothing };
        let all = Prompt { all: true, ..some };
        for key in ["enter", "tab"] {
            assert!(!answered_enough(key, false, nothing), "{key}");
            assert!(!answered_enough(key, false, some), "{key}: a better one may come");
            assert!(answered_enough(key, false, all), "{key}");
            assert!(answered_enough(key, false, Prompt { picked: true, ..some }), "{key}: what the user has chosen stays");
            assert!(!answered_enough(key, false, Prompt { picked: true, ..nothing }), "{key}: that was a result of the text before");
        }
        let shell = Prompt { shell: true, ..nothing };
        assert!(answered_enough("enter", false, shell), "it runs as it stands");
        assert!(!answered_enough("tab", false, shell), "but there is nothing yet to complete it with");
    }

    #[test]
    fn keys_that_move_need_something_to_move_in() {
        let nothing = Prompt::default();
        let (some, recalled) = (Prompt { some: true, ..nothing }, Prompt { recalled: true, ..nothing });
        for (key, control) in [("up", false), ("down", false), ("n", true), ("p", true)] {
            assert_eq!([nothing, some, recalled].map(|p| answered_enough(key, control, p)), [false, true, true], "{key}");
        }
        for key in ["pageup", "pagedown"] {
            assert_eq!([nothing, some, recalled].map(|p| answered_enough(key, false, p)), [false, true, false], "{key}");
        }
    }

    #[test]
    fn letters_never_wait() {
        for key in ["n", "p", "a", "left", "backspace", "escape"] {
            assert!(answered_enough(key, false, Prompt::default()), "{key}");
        }
    }
}
