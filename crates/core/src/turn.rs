//! Which page gets the keyboard by itself: only the answer to the last thing the user did. A page may come at any time, and whoever types on
//! would otherwise type into it.
use std::time::{Duration, Instant};

/// A page that comes later than this has to be taken. Whoever asked for it may be about to type something else by then.
pub const SOON: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(crate) struct Turn {
    count: u64,
    /// The last Enter, click or call from outside, as long as a page may answer it.
    last: Option<(u64, Instant)>,
}

impl Turn {
    pub fn press(&mut self, now: Instant) -> u64 {
        self.count += 1;
        self.last = Some((self.count, now));
        self.count
    }
    pub fn typed(&mut self) {
        self.last = None;
    }
    pub fn takes(&mut self, press: u64, now: Instant) -> bool {
        self.last.take_if(|(last, at)| *last == press && now.duration_since(*at) < SOON).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::{SOON, Turn};
    use std::time::{Duration, Instant};

    #[test]
    fn only_the_answer_to_the_last_press() {
        let (mut turn, now) = (Turn::default(), Instant::now());
        assert!(!turn.takes(0, now), "nobody asked");
        let first = turn.press(now);
        assert!(!turn.takes(0, now), "a timer, while the user waits for something else");
        assert!(turn.takes(first, now));

        // The first one works on while the user starts something else, in the prompt or on another page.
        let (slow, other) = (turn.press(now), turn.press(now));
        assert!(!turn.takes(slow, now));
        assert!(turn.takes(other, now), "which the late one hasn't used up");
    }

    #[test]
    fn once_in_time_and_with_nothing_typed_since() {
        let (mut turn, now) = (Turn::default(), Instant::now());
        let press = turn.press(now);
        assert_eq!([turn.takes(press, now), turn.takes(press, now)], [true, false], "closed and opened again");

        let press = turn.press(now);
        turn.typed();
        assert!(!turn.takes(press, now));

        let press = turn.press(now);
        assert!(!turn.takes(press, now + SOON));
        assert!(turn.takes(press, now + SOON - Duration::from_millis(1)));
    }
}
