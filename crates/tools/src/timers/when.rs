//! What was typed after "remind": when, and what to say then. "tomorrow 9:00 rent", "me to call mum in 20 min", "every mon 19:00 bins".
//!
//! The time comes first or last. What could mean two things is asked back and never guessed.
use super::repeat::{self, Repeat};
use crate::dates::{self, Length, weekday};
use jiff::civil::{Date, Time, time};
use jiff::{Span, ZonedDateTime};

/// In bytes. A text isn't a novel.
const LONGEST: usize = 4000;
/// The longest time in words: "every 2 weeks on mon, tue, wed and thu at 8:00 and at 20:00 from 5 january 2027".
const MOST_WORDS: usize = 20;

#[derive(Clone, Debug, PartialEq)]
pub enum When {
    Once(ZonedDateTime),
    Again(Repeat),
}

#[derive(Debug, PartialEq)]
pub struct Wish {
    /// None: no time was in it.
    pub when: Option<When>,
    pub name: String,
}

struct Found {
    when: When,
    /// A time of day was said, or how long from now. Without one it is nine in the morning.
    clock: bool,
}

type Answer = Option<Result<Found, String>>;

pub fn read(text: &str, now: &ZonedDateTime) -> Result<Wish, String> {
    if text.len() > LONGEST {
        return Err("This is too long for a reminder".into());
    }
    // In quotes it is the text, whatever it looks like.
    if let Some((name, rest)) = quoted(text) {
        let words = lower(&rest);
        match time_of(&refs(&words), now) {
            Some(found) => return Ok(Wish { when: Some(found?.when), name }),
            None if words.is_empty() => return Ok(Wish { when: None, name }),
            None => {}
        }
    }
    let mut said: Vec<&str> = text.split_whitespace().collect();
    if said.first().is_some_and(|w| w.eq_ignore_ascii_case("me")) {
        said.remove(0);
    }
    let words = lower(text);
    let words = refs(&words[words.len() - said.len()..]);
    let first = (1..=words.len().min(MOST_WORDS)).rev().filter(|n| !the_day_alone(&words[..*n]));
    let first = first.into_iter().find_map(|n| Some((n, time_of(&words[..n], now)?)));
    let (n, found) = match first {
        Some((n, found)) => (n, Some(found?)),
        None => (0, None),
    };
    let rest = &words[n..];
    let last = at_the_end(rest, now);
    let Some(found) = found else {
        return Ok(match last {
            Some((m, found)) => Wish { when: Some(found?.when), name: name(&said[..m]) },
            None if matches!(words[..], ["every" | "each", ..]) => return Err(HOW_OFTEN.into()),
            None => Wish { when: None, name: name(&said) },
        });
    };
    if let Some(why) = goes_on(&found, rest, now) {
        return Err(why);
    }
    // "tomorrow call mum at 15:00": both are one time.
    if let Some((m, _)) = &last
        && let Some(both) = time_of(&[&words[..n], &rest[*m..]].concat(), now)
    {
        return Ok(Wish { when: Some(both?.when), name: name(&said[n..n + m]) });
    }
    if !found.clock {
        if let Some((m, _)) = last {
            let (one, other) = (words[..n].join(" "), rest[m..].join(" "));
            return Err(format!("Which time, “{one}” or “{other}”? Put the text in quotes: remind {one} \"…\""));
        }
        if let Some(hour) = rest.first().filter(|w| w.len() <= 2 && w.parse::<u8>().is_ok_and(|n| n <= 24)) {
            return Err(format!("Is {hour} the hour? Write {hour}:00, or put the text in quotes: \"{hour} …\""));
        }
    }
    Ok(Wish { when: Some(found.when), name: name(&said[n..]) })
}

pub const HOW_OFTEN: &str =
    "Write how often like this: every day 8:00, every weekday, every mon and thu 18:00, every 2 weeks, every month on the 1st";

/// This text so that `read` takes it for the text and not for a time.
pub fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The first text in quotes, and what is around it.
fn quoted(text: &str) -> Option<(String, String)> {
    let (before, rest) = text.split_once('"')?;
    let (mut name, mut chars) = (String::new(), rest.chars());
    loop {
        match chars.next()? {
            '"' => return Some((name.trim().into(), format!("{before} {}", chars.as_str()))),
            '\\' => name.extend(chars.next()),
            c => name.push(c),
        }
    }
}

/// One for each word of the text, without the signs behind it.
fn lower(text: &str) -> Vec<String> {
    let trim = |w: &str| if w.len() > 1 { w.trim_end_matches([';', ':']).to_lowercase() } else { w.to_lowercase() };
    text.split_whitespace().map(trim).collect()
}
fn refs(words: &[String]) -> Vec<&str> {
    words.iter().map(String::as_str).collect()
}

fn name(words: &[&str]) -> String {
    let is = |w: Option<&&str>, any: &[&str]| w.is_some_and(|w| any.iter().any(|a| w.eq_ignore_ascii_case(a)));
    let mut words = words;
    while is(words.first(), &["to", "that", "about", "-", "–", ":"]) {
        words = &words[1..];
    }
    while is(words.last(), &["at", "on", "-", "–", ":"]) {
        words = &words[..words.len() - 1];
    }
    words.join(" ")
}

/// "sun cream", "sat nav" and "wed" begin with a day only by accident, and so does "the sun".
fn the_day_alone(words: &[&str]) -> bool {
    matches!(words, ["the", day] if weekday(day).is_some()) || matches!(words, ["sun" | "sat" | "wed"])
}

/// A second time right behind the first, such as "8:00 and 20:00" or "15:00 - 16:00", or something else that a time can't say here.
fn goes_on(found: &Found, rest: &[&str], now: &ZonedDateTime) -> Option<String> {
    let [link, next @ ..] = rest else { return None };
    let again = matches!(found.when, When::Again(_));
    if again && matches!(*link, "until" | "till" | "except") {
        return Some(format!("A reminder can't say “{link}”: it repeats until you remove it"));
    }
    let another = (1..=next.len().min(3)).any(|n| time_of(&next[..n], now).is_some());
    (matches!(*link, "and" | "or" | "to" | "until" | "till" | "-" | "–" | "&") && another).then(|| {
        if again {
            HOW_OFTEN.into()
        } else {
            "One reminder rings at one time. Write one for each, or let it repeat: every day 8:00 and 20:00".into()
        }
    })
}

/// A time after the text, and at which word it begins. There it needs a sign that it is one: "dry clothes in the sun" is about no Sunday.
fn at_the_end(words: &[&str], now: &ZonedDateTime) -> Option<(usize, Result<Found, String>)> {
    let begin = words.len().saturating_sub(MOST_WORDS);
    let (at, found) = (begin..words.len()).filter(|i| *i > 0).find_map(|i| Some((i, time_of(&words[i..], now)?)))?;
    let (before, time) = (words[at - 1], &words[at..]);
    // "prepare for friday", "a table from 6 pm": the time belongs to the text.
    const TIED: &[&str] = &[
        "for", "until", "till", "by", "before", "after", "since", "from", "to", "and", "or", "than", "of", "about", "within", "-", "–", "&",
    ];
    if TIED.contains(&before) || the_day_alone(time) || (matches!(before, "in" | "on") && time[0] == "the") {
        return None;
    }
    let opens = matches!(time[0], "in" | "at" | "on" | "this" | "next" | "the" | "every" | "each" | "today" | "tomorrow" | "tonight");
    let digits = |w: &&str| w.starts_with(|c: char| c.is_ascii_digit()) && !w.contains(['/', '.']);
    let clear = opens || found.as_ref().map_or(true, |f| f.clock) || time.iter().any(|w| weekday(w).is_some());
    (clear || (time.iter().any(digits) && (time.len() > 1 || time[0].len() == 10))).then_some((at, found))
}

// ---------- times ----------

/// The time that all of these words together mean. An error is a question for the user.
fn time_of(words: &[&str], now: &ZonedDateTime) -> Answer {
    if words.iter().any(|w| matches!(*w, "every" | "each")) {
        let found = repeat::read(words, now)?;
        return Some(found.map(|(repeat, clock)| Found { when: When::Again(repeat), clock }));
    }
    once(words, now)
}

fn once(words: &[&str], now: &ZonedDateTime) -> Answer {
    if words.is_empty() || words.len() > 9 {
        return None;
    }
    let at = |when: ZonedDateTime, clock| Some(Ok(Found { when: When::Once(when), clock }));
    let text = words.join(" ");
    if let Some(length) = Length::parse(text.strip_prefix("in ").unwrap_or(&text)) {
        return at(now.checked_add(length.span()?).ok()?, true);
    }
    // The time of day can be in front, behind or between: "9:00 tomorrow", "tomorrow at 9 in the evening".
    let (clock, rest) = take_clock(words);
    let (part, soon, rest) = take_part(rest);
    let (today, clock_said) = (now.date(), clock.is_some() || part.is_some());
    if !clock_said && rest.is_empty() {
        return None;
    }
    let time = match clock {
        Some(clock) => match clock.time(part)? {
            Ok(time) => time,
            // Only a question if the rest of it is a day.
            Err(why) => return (rest.is_empty() || day(&rest, today).is_some()).then_some(Err(why)),
        },
        None => part.unwrap_or(Part::Morning).usual(),
    };
    let on = |day: Date| day.to_datetime(time).to_zoned_datetime(now.time_zone().clone()).ok();
    let ahead = on(today).is_some_and(|t| t > *now);
    let day = match rest[..] {
        [] if ahead || soon => today,
        [] => today.tomorrow().ok()?,
        // On a Friday morning "fri 18:00" is today.
        [one] | ["on", one] if clock_said && ahead && weekday(one) == Some(today.weekday()) => today,
        _ => day(&rest, today)?,
    };
    at(on(day)?, clock_said)
}

/// The day meant by all of these words. More than `dates::day` knows, because here a time is expected.
fn day(words: &[&str], today: Date) -> Option<Date> {
    let days = |n: i32| today.checked_add(Span::new().try_days(n).ok()?).ok();
    match words {
        ["on", rest @ ..] if !rest.is_empty() => day(rest, today),
        ["next", "week"] => days(7 - today.weekday().to_monday_zero_offset() as i32),
        ["next", "month"] => today.last_of_month().tomorrow().ok(),
        ["this" | "the", "weekend"] => days((5 - today.weekday().to_monday_zero_offset() as i32).max(0)),
        ["in", length @ ..] => {
            let length = Length::parse(&length.join(" ")).filter(|l| l.seconds == 0)?;
            today.checked_add(length.span()?).ok()
        }
        // "the 1st", "the last friday of the month": the next one that comes.
        ["the", rest @ ..] => {
            let rest = rest.strip_suffix(&["of", "the", "month"]).unwrap_or(rest);
            if the_day_alone(words) || rest.is_empty() {
                return None;
            }
            let rule = [&["every", "month"], rest].concat();
            let now = today.yesterday().ok()?.at(23, 59, 59, 0).to_zoned_datetime(jiff::tz::TimeZone::UTC).ok()?;
            match repeat::read(&rule, &now) {
                Some(Ok((month, _))) => Some(month.next(&now)?.date()),
                _ => dates::day(&rest.join(" "), today),
            }
        }
        _ => dates::day(&words.join(" "), today),
    }
}

/// "at 9", "6 pm", "18:00", "noon"
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clock {
    time: Time,
    /// From 1 to 12 without am or pm: with "evening" it is the later one.
    half: bool,
    /// Only the hour was said.
    bare: bool,
}

/// All of these words are one time of day.
pub fn clock(words: &[&str]) -> Option<Clock> {
    let (at, words) = match words {
        ["at", rest @ ..] => (true, rest),
        _ => (false, words),
    };
    match words {
        [hour] if at && hour.len() <= 2 && hour.bytes().all(|b| b.is_ascii_digit()) => {
            let hour: i8 = hour.parse().ok()?;
            Some(Clock { time: Time::new(hour, 0, 0, 0).ok()?, half: (1..=12).contains(&hour), bare: true })
        }
        [_] | [_, _] => {
            let text = words.join(" ");
            let time = dates::clock(&text)?;
            let digits = text.ends_with(|c: char| c.is_ascii_digit()) && !text.starts_with('0');
            Some(Clock { time, half: digits && (1..=12).contains(&time.hour()), bare: false })
        }
        _ => None,
    }
}

impl Clock {
    /// None if it can't be in this part of the day.
    pub fn time(self, part: Option<Part>) -> Option<Result<Time, String>> {
        let hour = self.time.hour();
        let later = || self.time.with().hour(hour + 12).build().ok().map(Ok);
        match part {
            None if self.bare && hour < 7 => {
                let evening = if hour > 0 { format!(" or {}:00", hour + 12) } else { " or midnight, 24:00 of the day before".into() };
                Some(Err(format!("Is that {hour}:00{evening}? Write it with the minutes")))
            }
            None => Some(Ok(self.time)),
            Some(Part::Morning) => (hour < 12).then_some(Ok(self.time)),
            // It is the day after then.
            Some(Part::Night) if hour < 5 || (hour == 12 && self.half) => {
                Some(Err("After midnight it is the next day. Write that day and the time, for example: tomorrow 1:00".into()))
            }
            Some(_) if self.half && hour < 12 => later(),
            Some(_) => (hour >= 12).then_some(Ok(self.time)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Morning,
    Afternoon,
    Evening,
    Night,
}

impl Part {
    /// When it is without a time.
    pub fn usual(self) -> Time {
        time([9, 15, 18, 20][self as usize], 0, 0, 0)
    }
}

pub fn part(word: &str) -> Option<Part> {
    Some(match word {
        "morning" => Part::Morning,
        "afternoon" => Part::Afternoon,
        "evening" => Part::Evening,
        "night" => Part::Night,
        _ => return None,
    })
}

/// Takes the time of day out, wherever it is, the longest first.
fn take_clock<'a>(words: &[&'a str]) -> (Option<Clock>, Vec<&'a str>) {
    for n in (1..=words.len().min(3)).rev() {
        for i in 0..=words.len() - n {
            if let Some(clock) = clock(&words[i..i + n]) {
                return (Some(clock), [&words[..i], &words[i + n..]].concat());
            }
        }
    }
    (None, words.to_vec())
}

/// The same for "in the evening" and "tonight". True for the one of today.
fn take_part(words: Vec<&str>) -> (Option<Part>, bool, Vec<&str>) {
    let find = |w: &&str| if *w == "tonight" { Some(Part::Night) } else { part(w) };
    let Some((i, found)) = words.iter().enumerate().find_map(|(i, w)| Some((i, find(w)?))) else { return (None, false, words) };
    let before = match words[..i] {
        [.., "in", "the"] => i - 2,
        [.., "this" | "at"] => i - 1,
        _ => i,
    };
    let soon = words[i] == "tonight" || words[before] == "this";
    (Some(found), soon, [&words[..before], &words[i + 1..]].concat())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dates::test_now;
    use jiff::civil::date;

    fn told(text: &str, now: &ZonedDateTime) -> String {
        match read(text, now) {
            Ok(Wish { when: Some(When::Once(t)), name }) => format!("{} {name}", t.strftime("%-d.%-m.%y %H:%M")),
            Ok(Wish { when: Some(When::Again(r)), name }) => format!("{r}: {name}"),
            Ok(Wish { when: None, name }) => format!("? {name}"),
            Err(why) => why,
        }
    }

    /// It is Thursday 24 December 2026, 22:15.
    #[test]
    #[rustfmt::skip]
    fn times_and_texts() {
        for (text, want) in [
            // As it was in drop 7.
            ("23:30 call Mum", "24.12.26 23:30 call Mum"), ("15:30 call", "25.12.26 15:30 call"), ("tomorrow 9:00 water", "25.12.26 09:00 water"), ("me to call at 23:30", "24.12.26 23:30 call"),
            ("me tomorrow to call", "25.12.26 09:00 call"), ("in 2 hours sleep", "25.12.26 00:15 sleep"), ("10m look", "24.12.26 22:25 look"), ("next friday 6 pm party", "1.1.27 18:00 party"),
            ("24 dec 2027 gifts", "24.12.27 09:00 gifts"), ("23:30", "24.12.26 23:30 "),
            // In front.
            ("tonight 23:00 lights", "24.12.26 23:00 lights"), ("tonight at 11 lights", "24.12.26 23:00 lights"), ("tomorrow evening water", "25.12.26 18:00 water"), ("fri evening at 7 cook", "25.12.26 19:00 cook"),
            ("in half an hour stretch", "24.12.26 22:45 stretch"), ("half an hour stretch", "24.12.26 22:45 stretch"), ("in 2 weeks renew", "7.1.27 22:15 renew"), ("in 3 days at 9:00 renew", "27.12.26 09:00 renew"),
            ("next week clean", "28.12.26 09:00 clean"), ("next month 10:00 clean", "1.1.27 10:00 clean"), ("this weekend clean", "26.12.26 09:00 clean"), ("the 1st rent", "1.1.27 09:00 rent"),
            ("on the 15th rent", "15.1.27 09:00 rent"), ("the last friday 17:00 drinks", "25.12.26 17:00 drinks"), ("the first mon of the month 8:00 bins", "4.1.27 08:00 bins"),
            ("9:00 tomorrow call", "25.12.26 09:00 call"), ("at 9 tomorrow call", "25.12.26 09:00 call"), ("tomorrow at 9 in the evening call", "25.12.26 21:00 call"), ("noon eat", "25.12.26 12:00 eat"),
            ("tomorrow: call", "25.12.26 09:00 call"), ("15:30 - call", "25.12.26 15:30 call"), ("Tomorrow 9:00 Ärzte", "25.12.26 09:00 Ärzte"), ("in the morning call", "25.12.26 09:00 call"),
            ("thu 23:00 call", "24.12.26 23:00 call"), ("thu 9:00 call", "31.12.26 09:00 call"), ("thu call", "31.12.26 09:00 call"), ("9am 1 march 2027 tax", "1.3.27 09:00 tax"),
            // At the end.
            ("call mom in 20 min", "24.12.26 22:35 call mom"), ("gym fri 8am", "25.12.26 08:00 gym"), ("gym on fri", "25.12.26 09:00 gym"), ("tea 10m", "24.12.26 22:25 tea"), ("call mom friday", "25.12.26 09:00 call mom"),
            ("me to call mom at 6pm", "25.12.26 18:00 call mom"), ("dentist next week", "28.12.26 09:00 dentist"), ("party 24 jan", "24.1.27 09:00 party"), ("party fri evening", "25.12.26 18:00 party"),
            ("cancel the gym at 6pm", "25.12.26 18:00 cancel the gym"), ("buy 2 tickets tomorrow", "25.12.26 09:00 buy 2 tickets"), ("rent on the 1st", "1.1.27 09:00 rent"), ("tax 2027-03-01", "1.3.27 09:00 tax"),
            // Around it.
            ("tomorrow call mom at 15:00", "25.12.26 15:00 call mom"), ("15:30 call mom on friday", "25.12.26 15:30 call mom"), ("in 2 weeks call at 9:00", "7.1.27 09:00 call"),
            // Again and again.
            ("every day 8:00 pills", "every day at 08:00: pills"), ("bins every mon 19:00", "every Monday at 19:00: bins"), ("every day take pills at 8:00", "every day at 08:00: take pills"),
            ("every mon and thu 19:00 bins", "every Monday and Thursday at 19:00: bins"), ("every morning vitamins", "every day at 09:00: vitamins"), ("rent on the 1st of every month", "every month on the 1st at 09:00: rent"),
            ("every year mar 14 Alice's birthday", "every year on 14 March at 09:00: Alice's birthday"), ("each weekday 9:30 standup", "every weekday at 09:30: standup"),
            // A text that looks like a time.
            ("15:30 call about the 17:00 meeting", "25.12.26 15:30 call about the 17:00 meeting"), ("9:00 prepare for friday", "25.12.26 09:00 prepare for friday"), ("tomorrow prepare for friday", "25.12.26 09:00 prepare for friday"),
            ("10m \"5 min walk\"", "24.12.26 22:25 5 min walk"), ("\"tomorrow never dies\" sat 20:00", "26.12.26 20:00 tomorrow never dies"), ("tomorrow \"9 lives\"", "25.12.26 09:00 9 lives"),
            (r#"10m "say \"hi\" \\o/""#, r#"24.12.26 22:25 say "hi" \o/"#), ("10m say \"hi\"", "24.12.26 22:25 say \"hi\""), ("tomorrow 9:00 check every door", "25.12.26 09:00 check every door"),
            ("sun cream tomorrow", "25.12.26 09:00 sun cream"), ("the sun rises tomorrow 7:00", "25.12.26 07:00 the sun rises"),
            // No time at all.
            ("call mum", "? call mum"), ("", "? "), ("25:00 call", "? 25:00 call"), ("dry clothes in the sun", "? dry clothes in the sun"), ("prepare for friday 15:00", "? prepare for friday 15:00"),
            ("finish it by friday", "? finish it by friday"), ("watch it for 2 hours", "? watch it for 2 hours"), ("where we sat", "? where we sat"), ("eat 1/2", "? eat 1/2"), ("check every door", "? check every door"),
        ] {
            assert_eq!(told(text, &test_now()), want, "{text}");
        }
    }

    /// Two meanings: it asks, in one line.
    #[test]
    #[rustfmt::skip]
    fn asks_back() {
        for (text, part) in [
            ("at 5 call", "5:00 or 17:00"), ("call at 5", "5:00 or 17:00"), ("tomorrow at 0 call", "0:00"), ("every day at 6 pills", "6:00 or 18:00"), ("tonight 1:00 call", "next day"), ("tonight at 12 call", "next day"),
            ("tomorrow 2 tickets", "Is 2 the hour"), ("8:00 and 20:00 pills", "One reminder rings at one time"), ("15:00 to 16:00 meeting", "One reminder"), ("15:00 - 16:00 meeting", "One reminder"),
            ("mon call mom tomorrow", "“mon” or “tomorrow”"), ("every day call on friday", "“every day” or “on friday”"), ("every day until friday pills", "until"), ("every hour drink", "every weekday"),
            ("every second friday bins", "every 2 weeks"), ("every", "every weekday"), ("every mon 9:00 and tue 10:00 gym", "every weekday"),
        ] {
            let why = told(text, &test_now());
            assert!(why.contains(part) && !why.contains('\n'), "{text}: {why}");
        }
        assert!(read(&"word ".repeat(1000), &test_now()).unwrap_err().contains("too long"));
    }

    /// The hour between 2:00 and 3:00 on 28 March 2027 isn't there.
    #[test]
    fn a_time_that_is_skipped() {
        let now = date(2027, 3, 27).at(12, 0, 0, 0).in_tz("Europe/Berlin").unwrap();
        assert_eq!(told("tomorrow 2:30 look", &now), "28.3.27 03:30 look");
        assert_eq!(told("in 24 hours look", &now), "28.3.27 13:00 look");
        assert_eq!(told("in a day look", &now), "28.3.27 12:00 look");
    }

    #[test]
    fn what_is_quoted_comes_back() {
        for name in ["tea", "5 min walk", "a \"b\" \\ c", "x | y && z", "tomorrow 9:00", "ends with \\", "\"", "every day"] {
            let line = format!("tomorrow 9:00 {}", quote(name));
            assert_eq!(told(&line, &test_now()), format!("25.12.26 09:00 {name}"), "{line}");
        }
    }

    #[test]
    fn random_lines() {
        const PIECES: &[&str] = &[
            "5", "10", ":", " ", " ", " ", "m", "h", "min", "month", "for", "in", "at", "to", "me", "tomorrow", "24 dec", "friday", "9:00",
            "99999999999", "-", ".", "é", "\"", "pm", "years", "every", "and", "the", "last", "1st", "tonight", "evening", ",", "week",
            "from", "\\", "31", "feb", "next",
        ];
        let (mut seed, now, mut found) = (5u64, test_now(), 0);
        for _ in 0..30_000 {
            let mut next = |n: usize| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (seed >> 33) as usize % n
            };
            let line: String = (0..1 + next(12)).map(|_| PIECES[next(PIECES.len())]).collect();
            found += read(&line, &now).is_ok_and(|w| w.when.is_some()) as usize;
        }
        assert!(found > 1000, "{found}");
    }
}
