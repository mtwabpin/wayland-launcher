//! How times and reminders are said.
use super::list::{Clock, MINUTE, Past, Saved, What, zoned};
use super::when::quote;
use crate::dates::short_length;

/// "15:30", with the day when it isn't today.
pub fn at(time: i64, clock: Clock) -> String {
    let (then, now) = (zoned(time), zoned(clock.wall));
    match (then.date() - now.date()).get_days() {
        0 => then.strftime("%H:%M").to_string(),
        1 => then.strftime("%H:%M tomorrow").to_string(),
        -1 => then.strftime("%H:%M yesterday").to_string(),
        _ => then.strftime("%H:%M on %A %-d %B %Y").to_string(),
    }
}

pub fn capital(text: &str) -> String {
    let mut rest = text.chars();
    rest.next().into_iter().flat_map(char::to_uppercase).chain(rest).collect()
}

/// "1 reminder", "3 reminders"
pub fn several(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// "2 h 5 min", "12 days"
fn far(ms: i64) -> String {
    match ms / 86_400_000 {
        days @ 8.. => format!("{days} days"),
        _ => short_length(ms / 1000),
    }
}

/// ", 2 h ago", if it is more than a minute.
pub fn late(due: i64, clock: Clock) -> String {
    let late = clock.wall.saturating_sub(due);
    if late > MINUTE { format!(", {} ago", far(late)) } else { String::new() }
}

/// "At 15:30 tomorrow, in 17 h", "Every day at 08:00, next at 08:00 tomorrow"
pub fn coming(s: &Saved, clock: Clock) -> String {
    let next = at(s.due, clock);
    match &s.repeat {
        None => format!("At {next}, in {}", far(s.due.saturating_sub(clock.wall))),
        Some(rule) => {
            let short = if rule.moves() { ". In a month without this day on its last one" } else { "" };
            format!("{}, next at {next}{short}", capital(&rule.to_string()))
        }
    }
}

/// "Reminder for 08:00, 4 h ago, and 6 times before that since 08:00 on Friday …. Again at 08:00 tomorrow"
pub fn went_off(s: &Saved, missed: Option<(usize, i64)>, clock: Clock) -> String {
    let what = if s.what == What::Alarm { "Alarm" } else { "Reminder" };
    let mut text = format!("{what} for {}{}", at(s.due, clock), late(s.due, clock));
    if let Some((times, first)) = missed {
        text += &format!(", and {} before that, since {}", several(times, "time"), at(first, clock));
    }
    if let Some(rule) = &s.repeat {
        text += &format!(". Again at {}", at(rule.after(clock.wall), clock));
    }
    text
}

pub fn past(p: &Past, clock: Clock) -> String {
    format!("{}At {}{}", if p.done { "Done. " } else { "" }, at(p.saved.due, clock), late(p.saved.due, clock))
}

/// When and what, as it could be typed.
pub fn definition(s: &Saved) -> String {
    let when = match &s.repeat {
        Some(rule) => rule.typed(),
        None => zoned(s.due).strftime("%Y-%m-%d %H:%M").to_string(),
    };
    // A line with a text of a plugin in it is nothing that the user should press Enter on.
    if s.by.is_some() || s.name.is_empty() { when } else { format!("{when} {}", quote(&s.name)) }
}
