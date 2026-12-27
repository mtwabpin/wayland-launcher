//! Whether the window shall be there, and which time this is. Decided where the events come in, and not by the window itself, which can lag
//! behind: while one is still opening, the user may have hidden the launcher and shown it again.
use launcher_core::config::Place;
use launcher_core::{Engine, Event};
use std::sync::Mutex;

/// Grows with every change, and is odd while the window shall be there. The surface that takes the keyboard early, the keys it hears and the
/// window all belong to one such number. What one of an older time still does must not reach those of a newer one: a window that is about to be
/// replaced once let go of the keyboard for its successor, which wasn't there yet, and what was typed then was lost.
#[derive(Default)]
pub struct Wanted(Mutex<Time>);

#[derive(Default)]
struct Time {
    now: u32,
    /// The first window of this time. It has moved since then if `now` is later, and what was in it is in the one of now.
    first: u32,
}

impl Wanted {
    pub fn new(there: bool) -> Wanted {
        Wanted(Mutex::new(Time { now: there as u32, first: there as u32 }))
    }
    fn time(&self) -> std::sync::MutexGuard<'_, Time> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn now(&self) -> u32 {
        self.time().now
    }
    /// The number from now on, and whether this has changed anything.
    fn set(&self, there: bool) -> (u32, bool) {
        let mut time = self.time();
        let change = is_there(time.now) != there;
        if change {
            time.now += 1;
            time.first = time.now;
        }
        (time.now, change)
    }
    /// The window of this time goes. Nothing happens when that time is over already.
    pub fn end(&self, turn: u32) {
        let mut time = self.time();
        if time.now == turn {
            *time = Time { now: turn + 1, first: turn + 1 };
        }
    }
    /// An open window can't go to another place. So another one takes its place, with a number of its own like every window, or None if there is none.
    fn again(&self) -> Option<u32> {
        let mut time = self.time();
        is_there(time.now).then(|| {
            time.now += 2;
            time.now
        })
    }
    /// The window of this time has moved, or is about to: what is in it goes on in the next one.
    pub fn moved(&self, turn: u32) -> bool {
        let time = self.time();
        is_there(time.now) && time.first <= turn && turn < time.now
    }
    /// The time that keys from this one are for now. The window may have moved since they were typed, also more than once.
    pub fn goes_on(&self, turn: u32) -> u32 {
        if self.moved(turn) { self.now() } else { turn }
    }
}

pub fn is_there(turn: u32) -> bool {
    turn % 2 == 1
}

/// What the event means for the window, the number it belongs to, and whether it shows or hides it now, or moves it. `place` is where it was so far.
pub fn decide(event: Event, wanted: &Wanted, engine: &Engine, place: &mut Place) -> (Event, u32, bool) {
    if let Event::Config(config) = &event {
        let other = std::mem::replace(place, config.window.place) != config.window.place;
        let next = other.then(|| wanted.again()).flatten();
        return (event, next.unwrap_or_else(|| wanted.now()), next.is_some());
    }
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
    (event, turn, change)
}

#[cfg(test)]
mod tests {
    use super::Wanted;
    use launcher_core::config::{Config, Place, Window};
    use launcher_core::{Engine, Event, store::Memory};
    use std::sync::{Arc, mpsc::sync_channel};

    #[test]
    fn a_line_from_outside_is_a_press_only_while_the_window_is_hidden() {
        let (engine, _events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        let wanted = Wanted::default();
        let decide = |event| match super::decide(event, &wanted, &engine, &mut Default::default()) {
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
        let toggle = || super::decide(Event::Toggle { token: None }, &wanted, &engine, &mut Default::default()).1;
        let (first, hidden, second) = (toggle(), toggle(), toggle());
        assert!(first < hidden && hidden < second);
        wanted.end(first);
        assert_eq!(wanted.now(), second, "the first one has lost the focus to the second");
        wanted.end(second);
        assert!(!super::is_there(wanted.now()));
        assert_eq!(super::decide(Event::Hide, &wanted, &engine, &mut Default::default()).2, false, "it is hidden already");
    }

    #[test]
    fn a_window_that_moves_is_followed_by_another_with_the_same_things() {
        let (engine, _events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        let (wanted, mut place) = (Wanted::default(), Place::Middle);
        let mut decide = |event| {
            let (_, turn, change) = super::decide(event, &wanted, &engine, &mut place);
            (turn, change)
        };
        let to = |place| Event::Config(Arc::new(Config { window: Window { place, ..Config::default().window }, ..Config::default() }));
        assert_eq!(decide(to(Place::Top)), (0, false), "there is no window");
        let (first, _) = decide(Event::Toggle { token: None });
        assert_eq!(decide(to(Place::Top)), (first, false), "it opened there");
        assert!(!wanted.moved(first));
        let (second, moves) = decide(to(Place::Middle));
        assert!(moves && super::is_there(second) && second > first && wanted.moved(first) && !wanted.moved(second));
        // The one before has lost the keyboard to it.
        wanted.end(first);
        let (third, _) = decide(to(Place::Top));
        assert!(wanted.moved(first) && wanted.moved(second) && wanted.now() == third);
        assert_eq!([first, second, third].map(|t| wanted.goes_on(t)), [third; 3], "what was typed on the way arrives");
        // Hidden, and shown again: that one begins anew.
        assert!(decide(Event::Hide).1 && !wanted.moved(first) && !wanted.moved(third));
        assert!(decide(Event::Toggle { token: None }).1 && !wanted.moved(first) && !wanted.moved(third));
        assert_eq!([first, second, third].map(|t| wanted.goes_on(t)), [first, second, third], "and nothing from before then");
        // The same with another place while it is hidden: that is no move, and what was typed before it was hidden stays with that time.
        let (fifth, _) = decide(to(Place::Middle));
        assert!(decide(Event::Hide).1 && !decide(to(Place::Top)).1);
        assert_eq!(wanted.goes_on(fifth), fifth, "hidden");
        let (shown, _) = decide(Event::Toggle { token: None });
        let (moved, _) = decide(to(Place::Middle));
        assert!(shown > fifth && moved > shown);
        assert_eq!([first, third, fifth, shown].map(|t| wanted.goes_on(t)), [first, third, fifth, moved]);
    }
}
