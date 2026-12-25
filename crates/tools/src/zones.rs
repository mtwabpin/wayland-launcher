//! "time in Tokyo", "15:00 London in Kolkata".
use crate::Answer;
use crate::dates::{clock, distance, long_date};
use jiff::ZonedDateTime;
use jiff::tz::{Offset, TimeZone};
use std::collections::HashMap;
use std::sync::LazyLock;

/// Places that the system's list doesn't have, or has with another meaning. The list itself has about 400 cities.
const PLACES: &[(&str, &str)] = &[
    ("Asia/Kolkata", "india|ist|mumbai|delhi|new delhi|bangalore|bengaluru|chennai|hyderabad|pune|ahmedabad|goa"),
    ("Asia/Shanghai", "china|beijing|shenzhen|guangzhou|chengdu|hangzhou|wuhan"),
    ("Asia/Tokyo", "japan|jst|osaka|kyoto|nagoya|sapporo|fukuoka"),
    ("Asia/Seoul", "korea|south korea|kst|busan"),
    ("Asia/Ho_Chi_Minh", "vietnam|hanoi"),
    ("Asia/Makassar", "bali|denpasar"),
    ("Asia/Dubai", "abu dhabi|uae|emirates"),
    ("Asia/Jerusalem", "tel aviv|haifa"),
    ("Asia/Riyadh", "jeddah|mecca"),
    ("Asia/Karachi", "lahore|islamabad"),
    (
        "Europe/London",
        "uk|england|scotland|wales|great britain|bst|edinburgh|glasgow|manchester|birmingham|liverpool|leeds|bristol|cambridge|oxford|cardiff",
    ),
    ("Europe/Paris", "cet|cest|marseille|lyon|nice|toulouse|bordeaux|strasbourg"),
    ("Europe/Berlin", "munich|munchen|frankfurt|hamburg|cologne|koln|stuttgart|dusseldorf|leipzig|dresden"),
    ("Europe/Amsterdam", "holland|rotterdam|the hague|den haag|utrecht|eindhoven"),
    ("Europe/Madrid", "barcelona|valencia|seville|bilbao"),
    ("Europe/Rome", "milan|milano|naples|florence|venice|turin|bologna"),
    ("Europe/Zurich", "geneva|bern|basel|lausanne"),
    ("Europe/Brussels", "antwerp|ghent|bruges"),
    ("Europe/Lisbon", "wet|porto"),
    ("Europe/Stockholm", "gothenburg|malmo"),
    ("Europe/Warsaw", "krakow|gdansk|wroclaw"),
    ("Europe/Helsinki", "eet|eest|tampere"),
    ("Europe/Moscow", "russia|msk|st petersburg|saint petersburg"),
    ("Europe/Kyiv", "ukraine|kiev|lviv|odesa"),
    (
        "America/New_York",
        "est|edt|et|eastern|usa|nyc|new york city|washington|washington dc|boston|philadelphia|miami|atlanta|orlando|baltimore|pittsburgh|charlotte",
    ),
    (
        "America/Chicago",
        "cst|cdt|ct|central|houston|dallas|austin|san antonio|minneapolis|new orleans|nashville|st louis|kansas city|milwaukee",
    ),
    ("America/Denver", "mst|mdt|mt|mountain|salt lake city|albuquerque"),
    (
        "America/Los_Angeles",
        "pst|pdt|pt|pacific|san francisco|sf|la|seattle|san diego|las vegas|portland|san jose|sacramento|oakland|silicon valley|california",
    ),
    ("Pacific/Honolulu", "hawaii|hst"),
    ("America/Anchorage", "alaska"),
    ("America/Toronto", "ottawa|montreal|quebec"),
    ("America/Edmonton", "calgary"),
    ("America/Sao_Paulo", "brazil|rio|rio de janeiro|brasilia"),
    ("Australia/Sydney", "australia|aest|aedt|canberra|newcastle"),
    ("Australia/Perth", "awst"),
    ("Pacific/Auckland", "nz|nzst|nzdt|wellington|christchurch"),
    ("Africa/Johannesburg", "cape town|pretoria|durban"),
    ("Africa/Cairo", "alexandria"),
    ("Africa/Lagos", "abuja"),
    ("UTC", "utc|gmt|z|zulu|universal"),
];

struct Place {
    /// "Tokyo"
    name: String,
    zone: TimeZone,
}

/// A place in small letters and without accents, to the name of its time zone.
static KNOWN: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let mut all = HashMap::new();
    for (zone, names) in PLACES {
        all.extend(names.split('|').map(|n| (n.to_string(), zone.to_string())));
    }
    for zone in jiff::tz::db().available() {
        let zone = zone.as_str();
        if !zone.starts_with("Etc/") {
            let city = zone.rsplit('/').next().unwrap_or(zone).replace('_', " ").to_lowercase();
            all.entry(city).or_insert_with(|| zone.into());
            all.entry(zone.to_lowercase()).or_insert_with(|| zone.into());
        }
    }
    for (country, zone) in countries() {
        all.entry(country).or_insert(zone);
    }
    all
});

pub fn prepare() {
    LazyLock::force(&KNOWN);
}

/// Countries with one time zone, or where the first one in the list is that of the capital.
fn countries() -> Vec<(String, String)> {
    let folders = std::env::var("TZDIR").into_iter().chain(["/usr/share/zoneinfo".into(), "/etc/zoneinfo".into()]);
    let read = |folder: &str, file: &str| std::fs::read_to_string(format!("{folder}/{file}")).ok();
    let Some((codes, zones)) = folders.into_iter().find_map(|f| Some((read(&f, "iso3166.tab")?, read(&f, "zone1970.tab")?))) else {
        return vec![];
    };
    let rows = |text: &str| {
        text.lines().filter(|l| !l.starts_with('#')).map(|l| l.split('\t').map(String::from).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    let zones = rows(&zones);
    let zone = |code: &str| {
        // Their lists start with an island far away.
        if matches!(code, "AU" | "BR" | "CA" | "RU" | "US") {
            return None;
        }
        // Zones shared by countries are listed under the largest one. Prefer a zone of its own.
        let own = zones.iter().find(|z| z[0].split(',').next() == Some(code));
        own.or_else(|| zones.iter().find(|z| z[0].split(',').any(|c| c == code)))?.get(2).cloned()
    };
    rows(&codes).iter().filter_map(|c| Some((plain(c.get(1)?), zone(&c[0])?))).collect()
}

/// Small letters without accents.
fn plain(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| !matches!(c, '.' | ',' | '’' | '\''))
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' | 'ń' => 'n',
            'ł' => 'l',
            '-' | '_' => ' ',
            c => c,
        })
        .collect()
}

fn place(text: &str) -> Option<Place> {
    let key = plain(text.trim());
    let key = key.strip_suffix(" time").unwrap_or(&key);
    // "utc+2", "gmt-5:30"
    if let Some(rest) =
        text.trim().to_lowercase().strip_prefix("utc").or(text.trim().to_lowercase().strip_prefix("gmt")).filter(|r| !r.is_empty())
    {
        let sign = match rest.chars().next()? {
            '+' => 1,
            '-' | '−' => -1,
            _ => return None,
        };
        let (hours, minutes) =
            rest.trim_start_matches(['+', '-', '−']).split_once(':').unwrap_or((rest.trim_start_matches(['+', '-', '−']), "0"));
        let (hours, minutes): (i32, i32) =
            (hours.parse().ok().filter(|h| (0..=14).contains(h))?, minutes.parse().ok().filter(|m| (0..60).contains(m))?);
        let offset = Offset::from_seconds(sign * (hours * 3600 + minutes * 60)).ok()?;
        return Some(Place {
            name: format!(
                "UTC{}{hours}{}",
                if sign > 0 { "+" } else { "-" },
                if minutes > 0 { format!(":{minutes:02}") } else { String::new() }
            ),
            zone: TimeZone::fixed(offset),
        });
    }
    let zone = TimeZone::get(KNOWN.get(key)?).ok()?;
    // Short ones are abbreviations: EST, UK, NYC.
    let name = if key.len() <= 4 && !KNOWN[key].to_lowercase().ends_with(key) && key != "goa" && key != "bali" || key == "utc" {
        key.to_uppercase()
    } else {
        let start = |w: &str| {
            let mut rest = w.chars();
            rest.next().into_iter().flat_map(char::to_uppercase).chain(rest).collect::<String>()
        };
        let words = text.trim().to_lowercase();
        let words = words.strip_suffix(" time").unwrap_or(&words).split(' ');
        words.map(|w| if matches!(w, "of" | "de" | "and") { w.into() } else { start(w) }).collect::<Vec<_>>().join(" ")
    };
    Some(Place { name, zone })
}

fn difference(there: &ZonedDateTime, here: &ZonedDateTime) -> String {
    let minutes = (there.offset().seconds() - here.offset().seconds()) / 60;
    let length = crate::dates::short_length(minutes.abs() as i64 * 60);
    match minutes {
        0 => "same time".into(),
        1.. => format!("{length} ahead"),
        _ => format!("{length} behind"),
    }
}

fn shown(moment: &ZonedDateTime) -> String {
    moment.strftime("%H:%M").to_string()
}

fn now_in(place: &Place, now: &ZonedDateTime) -> Answer {
    let there = now.with_time_zone(place.zone.clone());
    let about = format!("{}, {}, {}", place.name, there.strftime("%A %-d %B"), difference(&there, now));
    Answer { shown: shown(&there), copied: shown(&there), about, explain: true, more: vec![] }
}

/// "tokyo", "15:00 london in tokyo": after the word "time".
pub fn asked(text: &str, now: &ZonedDateTime) -> Option<Answer> {
    answer(text, now).or_else(|| answer(&format!("time {text}"), now))
}

/// The time here, for "time" alone.
pub fn here(now: &ZonedDateTime) -> Answer {
    let zone = now.time_zone().iana_name().map(|z| z.rsplit('/').next().unwrap_or(z).replace('_', " "));
    let about = [Some(long_date(now.date())), zone].into_iter().flatten().collect::<Vec<_>>().join(", ");
    Answer { shown: shown(now), copied: shown(now), about, explain: true, more: vec![] }
}

/// None when the line isn't about time in another place.
pub fn answer(line: &str, now: &ZonedDateTime) -> Option<Answer> {
    if line.len() > 100 {
        return None;
    }
    let line = line.trim().trim_end_matches('?').to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    let asked = [
        "what time is it in ", "what is the time in ", "whats the time in ", "what's the time in ", "current time in ", "time in ",
        "time at ", "now in ", "time ",
    ];
    if let Some(rest) = asked.iter().find_map(|a| line.strip_prefix(a)) {
        return Some(now_in(&place(rest)?, now));
    }

    // A time at the start: one or two words.
    let spaces: Vec<usize> = line.match_indices(' ').map(|(i, _)| i).collect();
    let time = spaces.iter().take(2).rev().find_map(|i| Some((clock(&line[..*i])?, &line[i + 1..])));
    let Some((time, rest)) = time else {
        return line.strip_suffix(" time").and_then(place).map(|p| now_in(&p, now));
    };
    let split = [" to ", " in ", " into "].iter().find_map(|w| {
        // The last one that works: "15:00 dar es salaam in rio de janeiro".
        line_splits(rest, w).find_map(|(a, b)| Some((place(a)?, place(b)?)))
    });
    let (from, to) = if let Some((from, to)) = split {
        (from, Some(to))
    } else if let Some(to) = ["to ", "in "].iter().find_map(|w| rest.strip_prefix(w)) {
        (Place { name: "here".into(), zone: now.time_zone().clone() }, Some(place(to)?))
    } else {
        (place(rest)?, None)
    };
    let (to, zone) = to.map_or(("here".to_string(), now.time_zone().clone()), |t| (t.name, t.zone));
    let start = now.with_time_zone(from.zone.clone()).date().to_datetime(time).to_zoned_datetime(from.zone).ok()?;
    let there = start.with_time_zone(zone);
    let day = match distance(start.date(), there.date()).as_str() {
        "today" => String::new(),
        "tomorrow" => "the next day, ".into(),
        _ => "the day before, ".into(),
    };
    Some(Answer {
        shown: shown(&there),
        copied: shown(&there),
        about: format!("{to}, {day}{}", difference(&there, &start)),
        explain: true,
        more: vec![],
    })
}

fn line_splits<'a>(text: &'a str, word: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
    text.rmatch_indices(word).map(move |(i, w)| (&text[..i], &text[i + w.len()..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dates::test_now;

    #[test]
    fn times() {
        // It is 22:15 in Berlin, an hour ahead of UTC.
        for (line, want, about) in [
            ("time in tokyo", "06:15", "Tokyo, Friday 25 December, 8 h ahead"),
            ("time new york", "16:15", "New York, Thursday 24 December, 6 h behind"),
            ("Time in São Paulo?", "18:15", "São Paulo, Thursday 24 December, 4 h behind"),
            ("what time is it in india", "02:45", "India, Friday 25 December, 4 h 30 min ahead"),
            ("kathmandu time", "03:00", "Kathmandu, Friday 25 December, 4 h 45 min ahead"),
            ("time in japan", "06:15", "Japan, Friday 25 December, 8 h ahead"),
            ("time in new zealand", "10:15", "New Zealand, Friday 25 December, 12 h ahead"),
            ("time in austria", "22:15", "Austria, Thursday 24 December, same time"),
            ("time in rio de janeiro", "18:15", "Rio de Janeiro, Thursday 24 December, 4 h behind"),
            ("utc time", "21:15", "UTC, Thursday 24 December, 1 h behind"),
            ("time in utc+5:30", "02:45", "UTC+5:30, Friday 25 December, 4 h 30 min ahead"),
            ("time in gmt-3", "18:15", "UTC-3, Thursday 24 December, 4 h behind"),
            ("time est", "16:15", "EST, Thursday 24 December, 6 h behind"),
            ("15:00 london in kolkata", "20:30", "Kolkata, 5 h 30 min ahead"),
            ("3pm new york to tokyo", "05:00", "Tokyo, the next day, 14 h ahead"),
            ("3 pm new york to london", "20:00", "London, 5 h ahead"),
            ("8:00 tokyo in los angeles", "15:00", "Los Angeles, the day before, 17 h behind"),
            ("15:00 to tokyo", "23:00", "Tokyo, 8 h ahead"),
            ("15:00 tokyo", "07:00", "here, 8 h behind"),
            ("noon utc", "13:00", "here, 1 h ahead"),
        ] {
            let a = answer(line, &test_now()).unwrap_or_else(|| panic!("{line}"));
            assert_eq!((a.shown.as_str(), a.about.as_str()), (want, about), "{line}");
        }
        assert_eq!(here(&test_now()).about, "Thursday 24 December 2026, Berlin");
    }

    #[test]
    fn other_lines_have_no_place() {
        for line in [
            "", "time", "tokyo", "time in", "time in nowhere", "time machine", "15:00", "15:00 meeting", "3pm to", "screen time",
            "utc+99 time", "in tokyo", "timer 10m", "5 km in tokyo", "time utc+é",
        ] {
            assert!(answer(line, &test_now()).is_none(), "{line}");
        }
    }

    #[test]
    fn every_place_has_a_zone() {
        for (name, zone) in KNOWN.iter() {
            assert!(TimeZone::get(zone).is_ok(), "{name}: {zone}");
            place(name);
        }
        assert!(KNOWN.len() > 700, "{}", KNOWN.len());
    }
}
