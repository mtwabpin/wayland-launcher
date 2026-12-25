//! What rings when, with clocks that only the test sets.
use super::*;
use jiff::civil::date;
use list::{MINUTE, Past};
use repeat::Repeat;

const START: Clock = Clock { wall: 1_000 * MINUTE, steady: 5 * MINUTE };

/// So many minutes later on both clocks.
fn later(wall: i64, steady: i64) -> Clock {
    Clock { wall: START.wall + wall * MINUTE, steady: START.steady + steady * MINUTE }
}

/// "Timer", "Reminder", "Reminder -60 3" with the time that it is about and how many came before, "Ring", "Quiet"
fn news(list: &mut List, clock: Clock) -> Vec<String> {
    let minutes = |ms: i64| (ms - START.wall) / MINUTE;
    let said = |n: News| match n {
        News::Timer(_) => "Timer".to_string(),
        News::Reminder { saved, missed: None } => format!("Reminder {}", minutes(saved.due)),
        News::Reminder { saved, missed: Some((times, first)) } => {
            format!("Reminder {} and {times} since {}", minutes(saved.due), minutes(first))
        }
        News::Ring { saved, .. } => format!("Ring {}", minutes(saved.due)),
        News::Quiet { saved, .. } => format!("Quiet {}", minutes(saved.due)),
    };
    list.take_due(clock).0.into_iter().map(said).collect()
}

fn rule(text: &str, from: Clock) -> Option<Repeat> {
    let words: Vec<&str> = text.split(' ').collect();
    Some(repeat::read(&words, &zoned(from.wall)).unwrap().unwrap().0)
}

/// A timer of 10 minutes and a reminder in 10 minutes, and what happens to the clocks.
#[test]
fn clocks_that_jump() {
    let list = || {
        let mut list = List::default();
        list.add(saved(What::Timer, START.wall, START.wall + 10 * MINUTE), START);
        list.add(saved(What::Reminder, START.wall, START.wall + 10 * MINUTE), START);
        list
    };
    // An ordinary day, or asleep in between: once each, late or not.
    let mut l = list();
    assert_eq!(news(&mut l, later(9, 9)), [""; 0]);
    assert_eq!(news(&mut l, later(300, 300)), ["Timer", "Reminder 10"]);
    assert_eq!(news(&mut l, later(301, 301)), [""; 0]);
    assert_eq!((l.pending.len(), l.past.len(), l.last_rang), (0, 1, Some(2)));
    // Set an hour ahead: the reminder's time has come, the timer's not.
    let mut l = list();
    assert_eq!(news(&mut l, later(61, 1)), ["Reminder 10"]);
    assert_eq!(l.pending[0].saved.due, later(70, 0).wall);
    assert_eq!(news(&mut l, later(70, 10)), ["Timer"]);
    // Set an hour back: the timer doesn't wait for it.
    let mut l = list();
    assert_eq!(news(&mut l, later(-50, 10)), ["Timer"]);
    assert_eq!(news(&mut l, later(9, 69)), [""; 0]);
    assert_eq!(news(&mut l, later(10, 70)), ["Reminder 10"]);
}

/// Every day at the time of the start.
fn daily() -> List {
    let mut list = List::default();
    let at = zoned(START.wall).strftime("every day %H:%M").to_string();
    let repeat = rule(&at, later(-1, 0));
    let due = repeat.as_ref().unwrap().after(START.wall);
    list.add(Saved { repeat, ..saved(What::Reminder, START.wall, due) }, START);
    list
}
const DAY: i64 = 24 * 60;

#[test]
fn again_and_again() {
    let mut l = daily();
    assert_eq!(l.next(), Some(later(DAY, 0).wall));
    assert_eq!(news(&mut l, later(DAY, DAY)), [format!("Reminder {DAY}")]);
    assert_eq!(news(&mut l, later(DAY + 1, DAY + 1)), [""; 0]);
    assert_eq!((l.next(), l.past.len()), (Some(later(2 * DAY, 0).wall), 1));
    // The computer was off for a week: it rings once, for the last time that is over, and says so.
    assert_eq!(news(&mut l, later(9 * DAY + 90, 0)), [format!("Reminder {} and 7 since {}", 9 * DAY, 2 * DAY)]);
    assert_eq!(news(&mut l, later(9 * DAY + 91, 0)), [""; 0]);
    // Among the past ones there is only the last time.
    assert_eq!(l.past.iter().map(|p| p.saved.due).collect::<Vec<_>>(), [later(9 * DAY, 0).wall]);

    // Somebody set the clock a month ahead, and back again: it doesn't stay silent for a month.
    assert_eq!(news(&mut l, later(39 * DAY, 0)).len(), 1);
    assert_eq!(news(&mut l, later(9 * DAY + 100, 0)), [""; 0]);
    assert_eq!(l.next(), Some(later(10 * DAY, 0).wall));
    // A minute back right after it rang: not twice.
    assert_eq!(news(&mut l, later(10 * DAY, 0)).len(), 1);
    assert_eq!(news(&mut l, later(10 * DAY - 1, 0)), [""; 0]);
    assert_eq!(news(&mut l, later(10 * DAY + 5, 0)), [""; 0]);
}

/// An alarm rings each minute, until somebody stops it or for ten minutes.
#[test]
fn an_alarm() {
    let mut list = List::default();
    list.add(saved(What::Alarm, START.wall, START.wall + 5 * MINUTE), START);
    assert_eq!(news(&mut list, later(5, 0)), ["Ring 5"]);
    assert_eq!(news(&mut list, Clock { wall: later(5, 0).wall + 30_000, steady: 0 }), [""; 0]);
    assert_eq!(list.next(), Some(later(6, 0).wall));
    assert_eq!(news(&mut list, later(6, 0)), ["Ring 5"]);
    // Two minutes asleep: it doesn't ring twice to catch up.
    assert_eq!(news(&mut list, later(9, 0)), ["Ring 5"]);
    assert_eq!(list.next(), Some(later(10, 0).wall));
    // A restart while it rings: it goes on.
    let before = list.pending.remove(0).saved;
    assert_eq!((before.rings, list.past.len()), (Some(later(5, 0).wall), 1));
    list.add(before, later(9, 0));
    assert_eq!(news(&mut list, later(9, 0)), ["Ring 5"]);
    assert_eq!(news(&mut list, later(15, 0)), ["Quiet 5"]);
    assert_eq!((list.pending.len(), list.past.len(), list.past[0].done), (0, 1, false));

    // Off when it was due, and on again much later: it is no alarm any more, only news.
    list.add(saved(What::Alarm, START.wall, later(20, 0).wall), START);
    assert_eq!(news(&mut list, later(31, 0)), ["Reminder 20"]);
    assert_eq!(list.pending.len(), 0);
    // One that repeats stays, and the next time ends the one before.
    let every = |minute: i64| zoned(later(minute, 0).wall).strftime("%H:%M").to_string();
    let repeat = rule(&format!("every day at {} and {}", every(40), every(45)), later(35, 0));
    list.add(Saved { repeat, ..saved(What::Alarm, later(35, 0).wall, later(40, 0).wall) }, later(35, 0));
    assert_eq!(news(&mut list, later(40, 0)), ["Ring 40"]);
    assert_eq!(news(&mut list, later(45, 0)), ["Quiet 40", "Ring 45"]);
    assert_eq!(news(&mut list, later(55, 0)), ["Quiet 45"]);
    assert_eq!(list.next(), Some(later(40 + DAY, 0).wall));
}

/// The computer is taken to another time zone: 8:00 is 8:00 there.
#[test]
fn another_time_zone() {
    let now = date(2027, 6, 1).at(12, 0, 0, 0).in_tz("Europe/Berlin").unwrap();
    let rule = repeat::read(&["every", "day", "8:00"], &now).unwrap().unwrap().0;
    let next = |zone: &str| rule.next(&now.in_tz(zone).unwrap()).unwrap().strftime("%d %H:%M %Q").to_string();
    assert_eq!([next("Europe/Berlin"), next("America/New_York")], ["02 08:00 Europe/Berlin", "01 08:00 America/New_York"]);
}

/// Undo takes back exactly one step, and undo of undo is the step again.
#[test]
fn steps_and_the_way_back() {
    let mut list = List::default();
    let ids: Vec<u64> = (0..3).map(|i| list.add(saved(What::Reminder, START.wall, later(10 + i, 0).wall), START)).collect();
    list.went_off(Saved { id: 9, ..saved(What::Reminder, 0, 5) }, false);
    let state = |list: &List| {
        let mut all: Vec<Saved> = list.pending.iter().map(|p| p.saved.clone()).collect();
        all.sort_by_key(|s| s.id);
        (all, list.past.clone())
    };
    let before = state(&list);
    let past = Past { saved: Saved { id: ids[0], ..saved(What::Reminder, 0, 7) }, done: true };
    let step = Step { take: vec![ids[0], ids[2]], put: vec![saved(What::Reminder, 1, 2)], take_past: vec![9], put_past: vec![past] };
    let (back, gone) = list.apply(step, START);
    let after = state(&list);
    assert_eq!((gone.len(), after.0.len(), after.1.len()), (2, 2, 1));
    let (again, _) = list.apply(back, START);
    assert_eq!(state(&list), before);
    list.apply(again, START);
    assert_eq!(state(&list), after);
}
