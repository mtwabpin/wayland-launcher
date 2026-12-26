//! Which days somebody means: "7", "fri", "next week", "dec", "2027-12".
use jiff::civil::{Date, Weekday};
use jiff::{Span, ToSpan};

/// From this day on, so many days.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Days {
    pub first: Date,
    pub count: i64,
}

/// As many as the setting takes.
pub const MOST: i64 = 90;

impl Days {
    pub fn end(&self) -> Date {
        self.first.saturating_add(Span::new().days(self.count))
    }

    /// No error says what was typed: it may be an address that lacks the word “add”.
    pub fn read(text: &str, today: Date, usual: u32) -> Result<Days, String> {
        let text = text.trim().to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
        let from = |first: Date, count: i64| Ok(Days { first, count });
        let monday = today.saturating_sub((today.weekday().to_monday_zero_offset() as i64).days());
        let number = text.strip_suffix(" days").or(text.strip_suffix(" day")).unwrap_or(&text);
        if let Ok(count) = number.parse::<i64>() {
            return match (1..=MOST).contains(&count) {
                true => from(today, count),
                false => Err(format!("the agenda shows 1 to {MOST} days")),
            };
        }
        match text.as_str() {
            "" => from(today, (usual as i64).clamp(1, MOST)),
            "today" | "tonight" => from(today, 1),
            "week" => from(today, 7),
            "month" => from(today, 31),
            "this week" => from(today, (monday.saturating_add(7.days()) - today).get_days() as i64),
            "next week" => from(monday.saturating_add(7.days()), 7),
            "weekend" | "this weekend" => match today.weekday() {
                Weekday::Sunday => from(today, 1),
                _ => from(monday.saturating_add(5.days()), 2),
            },
            "next weekend" => from(monday.saturating_add(12.days()), 2),
            "next month" => {
                let first = today.first_of_month().saturating_add(1.month());
                from(first, first.days_in_month() as i64)
            }
            _ => {
                let day = |today| launcher_tools::day(&text, today);
                let found = day(today).ok_or("which day? Try: agenda fri, agenda 7, agenda next week")?;
                // On a Friday “fri” is today. For a reminder it is the one in a week.
                let is_today = !text.contains("next") && today.yesterday().ok().and_then(day) == Some(today);
                from(if is_today && found == today.saturating_add(7.days()) { today } else { found }, 1)
            }
        }
    }
}

const MONTHS: [&str; 12] =
    ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];

/// The first day of the month that is meant. A name without a year is the coming one, and this month counts.
pub fn month(text: &str, today: Date) -> Result<Date, String> {
    let text = text.trim().to_lowercase();
    let words: Vec<&str> =
        text.split(|c: char| c.is_whitespace() || matches!(c, '-' | '/' | ',' | '.')).filter(|w| !w.is_empty()).collect();
    let this = today.first_of_month();
    let name = |w: &str| {
        let long = w.len() >= 3;
        let named = MONTHS.iter().position(|m| m.starts_with(w)).filter(|_| long).map(|i| i as i8 + 1);
        named.or(if w == "sept" { Some(9) } else { None })
    };
    let number = |w: &str| w.parse::<i8>().ok().filter(|m| w.len() <= 2 && (1..=12).contains(m));
    let year = |w: &str| w.parse::<i16>().ok().filter(|y| w.len() == 4 && (1..=9990).contains(y));
    let of = |year: i16, month: i8| Date::new(year, month, 1).ok();
    let coming = |month: i8| of(this.year() + (month < this.month()) as i16, month);
    let found = match words[..] {
        [] => Some(this),
        ["this", "month"] => Some(this),
        ["next"] | ["next", "month"] => this.checked_add(1.month()).ok(),
        ["last"] | ["last", "month"] => this.checked_sub(1.month()).ok(),
        [m] => name(m).or(number(m)).and_then(coming),
        [a, b] => match (year(a), year(b)) {
            (Some(y), None) => name(b).or(number(b)).and_then(|m| of(y, m)),
            (None, Some(y)) => name(a).or(number(a)).and_then(|m| of(y, m)),
            _ => None,
        },
        _ => None,
    };
    found.ok_or_else(|| "which month? Try: cal dec, cal dec 2027, cal 2027-12".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn days() {
        let friday = date(2026, 12, 25);
        let read = |text: &str, today: Date| Days::read(text, today, 3).map(|d| format!("{} {}", d.first, d.count)).unwrap_or_default();
        for (text, expected) in [
            ("", "2026-12-25 3"),
            ("7", "2026-12-25 7"),
            ("1 day", "2026-12-25 1"),
            ("90", "2026-12-25 90"),
            ("month", "2026-12-25 31"),
            ("today", "2026-12-25 1"),
            ("Tomorrow", "2026-12-26 1"),
            ("fri", "2026-12-25 1"),
            ("next fri", "2027-01-01 1"),
            ("sat", "2026-12-26 1"),
            ("14 march", "2027-03-14 1"),
            ("2027-01-05", "2027-01-05 1"),
            ("2027-01-01", "2027-01-01 1"),
            ("yesterday", "2026-12-24 1"),
            ("weekend", "2026-12-26 2"),
            ("week", "2026-12-25 7"),
            ("this week", "2026-12-25 3"),
            ("next  week", "2026-12-28 7"),
            ("next month", "2027-01-01 31"),
            ("0", ""),
            ("91", ""),
            ("-1", ""),
            ("99999999999999999999", ""),
            ("nonsense", ""),
        ] {
            assert_eq!(read(text, friday), expected, "{text}");
        }
        assert_eq!(read("weekend", date(2026, 12, 26)), "2026-12-26 2");
        assert_eq!(read("weekend", date(2026, 12, 27)), "2026-12-27 1");
        assert_eq!(read("next week", date(2026, 12, 27)), "2026-12-28 7");
        let secret = "https://example.org/private-abc";
        assert!(!Days::read(secret, friday, 3).unwrap_err().contains("abc"));
    }

    #[test]
    fn months() {
        let today = date(2026, 6, 15);
        for (text, expected) in [
            ("", "2026-06-01"),
            ("dec", "2026-12-01"),
            ("June", "2026-06-01"),
            ("may", "2027-05-01"),
            ("dec 2027", "2027-12-01"),
            ("2027-12", "2027-12-01"),
            ("12/2027", "2027-12-01"),
            ("2", "2027-02-01"),
            ("sept", "2026-09-01"),
            ("next month", "2026-07-01"),
            ("last", "2026-05-01"),
            ("13", ""),
            ("de", ""),
            ("2027", ""),
            ("2027-13", ""),
            ("mayor", ""),
            ("99999-1", ""),
        ] {
            assert_eq!(month(text, today).map(|d| d.to_string()).unwrap_or_default(), expected, "{text}");
        }
    }
}
