//! Whether the window shall be there, and which time this is. Decided where the events come in, and not by the window itself, which can lag
//! behind: while one is still opening, the user may have hidden the launcher and shown it again.
use launcher_core::{Engine, Event};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Grows with every change, and is odd while the window shall be there. The surface that takes the keyboard early, the keys it hears and the
/// window all belong to one such number. What one of an older time still does must not reach those of a newer one: a window that is about to be
/// replaced once let go of the keyboard for its successor, which wasn't there yet, and what was typed then was lost.
#[derive(Default)]
pub struct Wanted {
    turn: AtomicU32,
    first: Mutex<First>,
}

/// Text for the prompt of a window that is still opening. The user sees no window yet, but may be typing already, and that belongs after the text.
/// It can't wait in the queue with the other events: the window looks there after it has taken the keys.
#[derive(Default)]
struct First {
    /// With the number it belongs to.
    text: Option<(u32, String)>,
    /// The last window that has taken the keyboard. Text that comes later replaces what is in the prompt.
    settled: u32,
}

impl Wanted {
    pub fn new(there: bool) -> Wanted {
        Wanted { turn: AtomicU32::new(there as u32), ..Wanted::default() }
    }
    pub fn now(&self) -> u32 {
        self.turn.load(Relaxed)
    }
    /// The number from now on, and whether this has changed anything.
    fn set(&self, there: bool) -> (u32, bool) {
        match self.turn.try_update(Relaxed, Relaxed, |n| (is_there(n) != there).then_some(n + 1)) {
            Ok(before) => {
                self.first.lock().unwrap().text = None;
                (before + 1, true)
            }
            Err(now) => (now, false),
        }
    }
    /// The window of this time goes. Nothing happens when that time is over already.
    pub fn end(&self, turn: u32) {
        let _ = self.turn.compare_exchange(turn, turn + 1, Relaxed, Relaxed);
    }
    /// Keeps the text for a window that hasn't the keyboard yet. Otherwise it comes back, and goes to the window like everything else.
    fn keep(&self, turn: u32, text: String) -> Option<String> {
        let mut first = self.first.lock().unwrap();
        if first.settled == turn {
            return Some(text);
        }
        first.text = Some((turn, text));
        None
    }
    /// The text that was kept for the window of this time.
    pub fn text(&self, turn: u32) -> Option<String> {
        self.first.lock().unwrap().text.take_if(|t| t.0 == turn).map(|t| t.1)
    }
    /// The window of this time has the keyboard. What was kept until now is still there for it.
    pub fn settled(&self, turn: u32) {
        self.first.lock().unwrap().settled = turn;
    }
}

pub fn is_there(turn: u32) -> bool {
    turn % 2 == 1
}

/// What the event means for the window, the number it belongs to, and whether it shows or hides it now.
pub fn decide(event: Event, wanted: &Wanted, engine: &Engine) -> (Event, u32, bool) {
    let there = is_there(wanted.now());
    let event = match event {
        Event::Toggle { .. } if there => Event::Hide,
        Event::Toggle { token } => Event::Show { token, text: None },
        // Before the first letter can be typed, or not at all: whoever has opened the launcher may be in the middle of a word.
        Event::Reveal(press) => {
            let _ = press.send(if there { 0 } else { engine.press() });
            Event::Show { token: None, text: None }
        }
        other => other,
    };
    let show = matches!(event, Event::Show { .. });
    if !show && !matches!(event, Event::Hide | Event::Quit) {
        return (event, wanted.now(), false);
    }
    let (turn, change) = wanted.set(show);
    if change && !show {
        engine.typed(); // Perhaps there is no window yet that could say so.
    }
    let event = match event {
        Event::Show { token, text: Some(text) } => Event::Show { token, text: wanted.keep(turn, text) },
        other => other,
    };
    (event, turn, change)
}

#[cfg(test)]
mod tests {
    use super::Wanted;
    use launcher_core::{Engine, Event, store::Memory};
    use std::sync::{Arc, mpsc::sync_channel};

    #[test]
    fn a_line_from_outside_is_a_press_only_while_the_window_is_hidden() {
        let (engine, _events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        let wanted = Wanted::default();
        let decide = |event| match super::decide(event, &wanted, &engine) {
            (_, turn, true) => Some(super::is_there(turn)),
            _ => None,
        };
        let toggle = || decide(Event::Toggle { token: None });
        let reveal = || {
            let (press, answer) = sync_channel(1);
            (decide(Event::Reveal(press)), answer.recv().unwrap())
        };
        let (change, press) = reveal();
        assert!(change == Some(true) && engine.takes(press));
        // The engine doesn't know of the window yet, but the user may be typing already.
        assert!(!engine.visible());
        assert_eq!(reveal(), (None, 0));
        assert_eq!([toggle(), toggle()], [Some(false), Some(true)]);
        assert_eq!(reveal(), (None, 0));
        // Hidden before the page has come, and opened again for something else.
        assert_eq!(decide(Event::Hide), Some(false));
        let (_, press) = reveal();
        assert_eq!([toggle(), toggle()], [Some(false), Some(true)]);
        assert!(!engine.takes(press));
    }

    #[test]
    fn a_window_of_an_older_time_decides_nothing() {
        let (engine, _events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        let wanted = Wanted::default();
        let toggle = || super::decide(Event::Toggle { token: None }, &wanted, &engine).1;
        let (first, hidden, second) = (toggle(), toggle(), toggle());
        assert!(first < hidden && hidden < second);
        wanted.end(first);
        assert_eq!(wanted.now(), second, "the first one has lost the focus to the second");
        wanted.end(second);
        assert!(!super::is_there(wanted.now()));
        assert_eq!(super::decide(Event::Hide, &wanted, &engine).2, false, "it is hidden already");
    }

    #[test]
    fn text_waits_for_a_window_without_the_keyboard() {
        let (engine, _events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        let wanted = Wanted::default();
        let show = |text: &str| match super::decide(Event::Show { token: None, text: Some(text.into()) }, &wanted, &engine) {
            (Event::Show { text, .. }, turn, _) => (turn, text),
            _ => unreachable!(),
        };
        let hide = || super::decide(Event::Hide, &wanted, &engine);
        let kept = |text: &str| Some(text.to_string());
        assert_eq!([show("a"), show("b")], [(1, None), (1, None)]);
        assert_eq!([wanted.text(1), wanted.text(1)], [kept("b"), None], "the last one counts, once");
        // It comes when the window has just got the keyboard: before that, or after it, but it is never lost.
        assert_eq!(show("c"), (1, None));
        wanted.settled(1);
        assert_eq!([show("d").1, wanted.text(1)], [kept("d"), kept("c")]);
        // The next window has no keyboard at first either, and gets nothing that was meant for this one.
        hide();
        assert_eq!(show("e"), (3, None));
        assert_eq!(wanted.text(1), None);
        hide();
        assert_eq!(wanted.text(3), None);
    }
}
