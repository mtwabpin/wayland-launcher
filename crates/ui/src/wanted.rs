//! Whether the window shall be there. Decided where the events come in, and not by the window itself, which can lag behind.
use launcher_core::{Engine, Event};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// What the event means for the window, and whether that shows or hides it now.
pub fn decide(event: Event, wanted: &AtomicBool, engine: &Engine) -> (Event, Option<bool>) {
    let there = wanted.load(Relaxed);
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
    if !(show || matches!(event, Event::Hide | Event::Quit)) || wanted.swap(show, Relaxed) == show {
        return (event, None);
    }
    if !show {
        engine.typed(); // Perhaps there is no window yet that could say so.
    }
    (event, Some(show))
}

#[cfg(test)]
mod tests {
    use launcher_core::{Engine, Event, store::Memory};
    use std::sync::{Arc, atomic::AtomicBool, mpsc::sync_channel};

    #[test]
    fn a_line_from_outside_is_a_press_only_while_the_window_is_hidden() {
        let (engine, _events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        let wanted = AtomicBool::new(false);
        let decide = |event| super::decide(event, &wanted, &engine).1;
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
}
