//! Files, rules and time zones.
use super::*;

fn stamp(text: &str) -> DateTime {
    ics::Stamp::read(text).unwrap().time
}

/// Each line: start|rule|from|to|how many|the first eight and the last one.
fn rules(input: impl BufRead) -> usize {
    let mut wrong = vec![];
    let mut all = 0;
    for line in input.lines().map(Result::unwrap).filter(|l| !l.starts_with('#')) {
        let parts: Vec<&str> = line.split('|').collect();
        let [start, rule, from, to, count, some] = parts[..] else { panic!("{line}") };
        all += 1;
        let (start, from, to) = (stamp(start), stamp(from), stamp(to));
        let mut fuel = Fuel(20_000_000);
        let until = |text: &str| Some(stamp(text));
        let mut rule = Rule::parse(rule, start, false, until).unwrap_or_else(|| panic!("not understood: {line}"));
        rule.count_once(start, &mut fuel);
        let mut found = vec![];
        rule.walk(start, from, to, &mut fuel, &mut |t| {
            found.push(t);
            true
        });
        let mut expected: Vec<DateTime> = some.split(',').filter(|t| !t.is_empty()).map(stamp).collect();
        let last = expected.pop();
        let right = found.len().to_string() == count
            && found.last().copied() == last
            && found.iter().take(8).copied().eq(expected.iter().copied())
            && fuel.0 > 0;
        if !right {
            wrong.push(format!("{line}\n  {} {:?} … {:?}", found.len(), &found[..found.len().min(8)], found.last()));
        }
    }
    assert!(wrong.is_empty(), "{} of {all} are wrong:\n{}", wrong.len(), wrong[..wrong.len().min(20)].join("\n"));
    all
}

#[test]
fn rules_give_the_times_of_dateutil() {
    assert!(rules(&include_bytes!("../../tests/data/rules.txt")[..]) > 200);
}

/// Thousands more, made by tests/rules.py: the file is in RULES.
#[test]
#[ignore = "needs a file"]
fn many_rules() {
    let file = std::fs::File::open(std::env::var("RULES").expect("RULES=<file>")).unwrap();
    println!("{} rules", rules(BufReader::new(file)));
}

#[test]
fn whole_calendars_are_as_others_read_them() {
    let (from, to) = (seconds("2026-12-01T00:00:00+01:00"), seconds("2028-01-01T00:00:00+01:00"));
    for (name, text, expected) in [
        ("Work", include_str!("../../tests/data/google.ics"), include_str!("../../tests/data/google.txt")),
        ("Calendar", include_str!("../../tests/data/outlook.ics"), include_str!("../../tests/data/outlook.txt")),
        ("Different programs", include_str!("../../tests/data/others.ics"), include_str!("../../tests/data/others.txt")),
    ] {
        for text in [text.to_string(), text.replace('\n', "\r\n")] {
            let found = read(&text);
            assert_eq!((found.name.as_deref(), found.broken, found.whole), (Some(name), 0, true));
            // The night when the clocks go forward: the other library lets the event end before it begins.
            let strange = "1806197400|1806196500|Backup at night";
            let ours = "1806197400|1806200100|Backup at night";
            let expected: Vec<&str> = expected.lines().map(|l| if l == strange { ours } else { l }).collect();
            let found = times(&found, from, to);
            let missing: Vec<_> = expected.iter().filter(|l| !found.iter().any(|f| f == *l)).collect();
            let more: Vec<_> = found.iter().filter(|l| !expected.contains(&l.as_str())).collect();
            assert!(missing.is_empty() && more.is_empty(), "{name}: missing {missing:?}, too many {more:?}");
            assert_eq!(found.len(), expected.len());
        }
    }
}

/// By hand: https://www.rfc-editor.org/rfc/rfc5545 says what to do when the clock jumps.
#[test]
fn clocks_that_change() {
    let one = |start: &str, more: &str| {
        let found = read(&event(&format!("UID:x\nSUMMARY:x\nDTSTART;TZID=Europe/Berlin:{start}\n{more}")));
        times(&found, seconds("2026-01-01T00:00:00Z"), seconds("2028-01-01T00:00:00Z"))
    };
    let line = |from: &str, to: &str| vec![format!("{}|{}|x", seconds(from), seconds(to))];
    // 02:30 doesn't exist: it is an hour later on the clock.
    assert_eq!(one("20270328T023000", "DURATION:PT1H"), line("2027-03-28T01:30:00Z", "2027-03-28T02:30:00Z"));
    // 02:30 exists twice: the first one is meant.
    assert_eq!(one("20271031T023000", "DURATION:PT1H"), line("2027-10-31T00:30:00Z", "2027-10-31T01:30:00Z"));
    // A day has 23 hours there, 24 hours are 24 hours.
    assert_eq!(one("20270327T120000", "DURATION:P1D"), line("2027-03-27T11:00:00Z", "2027-03-28T10:00:00Z"));
    assert_eq!(one("20270327T120000", "DURATION:PT24H"), line("2027-03-27T11:00:00Z", "2027-03-28T11:00:00Z"));
    // Each hour through that night: none is there twice.
    let night = one("20270328T000000", "RRULE:FREQ=HOURLY;COUNT=5\nDURATION:PT5M");
    let starts: Vec<_> =
        night.iter().map(|l| l.split('|').next().unwrap().parse::<i64>().unwrap() - seconds("2027-03-27T23:00:00Z")).collect();
    assert_eq!(starts, [0, 3600, 7200, 10800]);
}

#[test]
fn zones_by_all_their_names() {
    let offset = |zone: &str, at: &str| {
        let zone = crate::zone::named(zone).unwrap_or_else(|| panic!("{zone}"));
        zone.to_offset(at.parse().unwrap()).seconds()
    };
    let (winter, summer) = ("2026-12-25T12:00:00Z", "2026-07-01T12:00:00Z");
    for (name, w, s) in [
        ("Europe/Berlin", 3600, 7200),
        ("W. Europe Standard Time", 3600, 7200),
        ("w. europe standard time", 3600, 7200),
        ("India Standard Time", 19800, 19800),
        ("Pacific Standard Time", -28800, -25200),
        ("/freeassociation.sourceforge.net/America/New_York", -18000, -14400),
        ("/citadel.org/20210210_1/America/Argentina/Buenos_Aires", -10800, -10800),
        ("tzone://Microsoft/Utc", 0, 0),
        ("\"Asia/Kathmandu\"", 20700, 20700),
        ("UTC", 0, 0),
        ("GMT", 0, 0),
    ] {
        assert_eq!((offset(name, winter), offset(name, summer)), (w, s), "{name}");
    }
    let long = "a/".repeat(200);
    for name in ["", "/", "///", "local", "Nowhere/Else", "../../etc/passwd", "/etc/passwd", "Europe", long.as_str(), "\0"] {
        assert!(crate::zone::named(name).is_none(), "{name}");
    }
    // One that nobody knows: the clock of the user counts, and the event isn't lost.
    let found = read(&event("UID:x\nSUMMARY:x\nDTSTART;TZID=Nowhere/Else:20261225T100000"));
    assert_eq!(times(&found, 0, i64::MAX >> 32), [format!("{0}|{0}|x", seconds("2026-12-25T09:00:00Z"))]);
}

#[test]
fn what_programs_write_in_other_ways() {
    let all = |text: &str| times(&read(text), seconds("2026-12-01T00:00:00Z"), seconds("2027-02-01T00:00:00Z"));
    // Folded in the middle of a letter, with tabs, and with the signs of iCalendar.
    let folded = b"BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:Caf\xc3\r\n \xa9\\, \\\"a\\\" \\\\ \r\n\tand\\nmore\r\nUID:x\r\nDTSTA\r\n RT:20261225T\r\n 100000Z\r\nEND:VEVENT\r\nEND:VCALENDAR";
    let found = ics::read(&folded[..], &berlin(), &mut budget()).unwrap();
    assert_eq!((&*found.events[0].title, found.whole), ("Café, \"a\" \\ and more", true));
    // Signs that turn the text around or hide something.
    let found = read(&event("UID:x\nSUMMARY:a\u{202e}b\u{200b}\u{7}c\nDTSTART:20261225T100000Z"));
    assert_eq!(&*found.events[0].title, "abc");
    // A day without an end, with the same end, and one that ends before it begins.
    for end in ["", "DTEND;VALUE=DATE:20261225", "DTEND;VALUE=DATE:20261201", "DURATION:PT0S"] {
        assert_eq!(all(&event(&format!("UID:x\nSUMMARY:x\nDTSTART;VALUE=DATE:20261225\n{end}"))), ["2026-12-25|2026-12-26|x"], "{end}");
    }
    let ten = seconds("2026-12-25T10:00:00Z");
    assert_eq!(all(&event("UID:x\nSUMMARY:x\nDTSTART:20261225T100000Z\nDTEND:20261225T090000Z")), [format!("{ten}|{ten}|x")]);
    // Exceptions as days, although the event has a time.
    let text = "UID:x\nSUMMARY:x\nDTSTART:20261225T100000Z\nRRULE:FREQ=DAILY;COUNT=3\nEXDATE;VALUE=DATE:20261226";
    assert_eq!(all(&event(text)), [format!("{ten}|{ten}|x"), format!("{0}|{0}|x", ten + 2 * 86400)]);
    // The first one of them all is taken away too.
    let text = "UID:x\nSUMMARY:x\nDTSTART:20261225T100000Z\nRRULE:FREQ=DAILY;COUNT=2\nEXDATE:20261225T100000Z";
    assert_eq!(all(&event(text)), [format!("{0}|{0}|x", ten + 86400)]);
    // The end of a rule with whole days as a time.
    let text = "UID:x\nSUMMARY:x\nDTSTART;VALUE=DATE:20261230\nRRULE:FREQ=DAILY;UNTIL=20270101T000000Z";
    assert_eq!(all(&event(text)), ["2026-12-30|2026-12-31|x", "2026-12-31|2027-01-01|x", "2027-01-01|2027-01-02|x"]);
    // Two events without a UID are two.
    let two =
        "BEGIN:VEVENT\nSUMMARY:a\nDTSTART:20261225T100000Z\nEND:VEVENT\nBEGIN:VEVENT\nSUMMARY:b\nDTSTART:20261225T100000Z\nEND:VEVENT";
    let found = read(&calendar(two));
    assert!(found.events.len() == 2 && found.events[0].id != found.events[1].id);
}

#[test]
fn older_versions_of_an_event() {
    let one = |more: &str| format!("BEGIN:VEVENT\nUID:a\nDTSTART;VALUE=DATE:20270104\n{more}\nEND:VEVENT\n");
    let on = |text: &str| {
        let found = read(&calendar(text));
        let all = times(&found, seconds("2026-01-01T00:00:00Z"), seconds("2028-01-01T00:00:00Z"));
        (all.iter().map(|l| format!("{} {}", &l[5..10], l.rsplit('|').next().unwrap())).collect::<Vec<_>>().join(", "), found.broken)
    };
    let weekly = "RRULE:FREQ=WEEKLY;COUNT=3";
    let (first, second) = (one(&format!("SUMMARY:Old\n{weekly}\nSEQUENCE:1")), one(&format!("SUMMARY:New\n{weekly}\nSEQUENCE:2")));
    let new = ("01-04 New, 01-11 New, 01-18 New".to_string(), 0);
    assert_eq!((on(&(first.clone() + &second)), on(&(second.clone() + &first))), (new.clone(), new));
    assert_eq!(on(&(first.clone() + &one("SEQUENCE:2\nSTATUS:CANCELLED"))).0, "");
    // The same twice is one. Without a number, two events with one UID are a mistake of the program that wrote them.
    let same = one("SUMMARY:x");
    assert_eq!(on(&(same.clone() + &same)).0, "01-04 x");
    assert_eq!(on(&(same + &one("SUMMARY:y"))).0, "01-04 x, 01-04 y");
    // One of them was moved. In the first file it was deleted after that.
    let moved =
        "BEGIN:VEVENT\nUID:a\nRECURRENCE-ID;VALUE=DATE:20270111\nDTSTART;VALUE=DATE:20270113\nSUMMARY:Moved\nSEQUENCE:1\nEND:VEVENT\n";
    let deleted = one(&format!("SUMMARY:New\n{weekly}\nSEQUENCE:2\nEXDATE;VALUE=DATE:20270111"));
    assert_eq!(on(&(moved.to_string() + &deleted)).0, "01-04 New, 01-18 New");
    assert_eq!(on(&(moved.to_string() + &second)).0, "01-04 New, 01-13 Moved, 01-18 New");
    // What programs write when there is no rule or no number.
    assert_eq!(on(&one("SUMMARY:x\nRRULE:")), ("01-04 x".into(), 0));
    assert_eq!(on(&one("SUMMARY:x\nRRULE:FREQ=WEEKLY;COUNT=-1;UNTIL=20270115")), ("01-04 x, 01-11 x".into(), 0));
    // What we leave out is said.
    assert_eq!(on(&one("SUMMARY:x\nRRULE:FREQ=WEEKLY;COUNT=2\nRRULE:FREQ=DAILY;COUNT=2")), ("01-04 x, 01-11 x".into(), 1));
    assert_eq!(on(&(second + &moved.replace(";VALUE=DATE:20270111", ";RANGE=THISANDFUTURE;VALUE=DATE:20270111"))).1, 1);
}

#[test]
fn broken_files() {
    // A rule that isn't understood: the event is there once, and it is said.
    for rule in
        ["FREQ=EVER", "FREQ=DAILY;BYEASTER=0", "FREQ=DAILY;INTERVAL=0", "FREQ=DAILY;BYMONTH=13", "RSCALE=CHINESE;FREQ=YEARLY", "FREQ="]
    {
        let found = read(&event(&format!("UID:x\nSUMMARY:x\nDTSTART:20261225T100000Z\nRRULE:{rule}")));
        assert_eq!((times(&found, 0, seconds("2030-01-01T00:00:00Z")).len(), found.broken), (1, 1), "{rule}");
    }
    // No date, or none that exists.
    for start in [
        "", "DTSTART:", "DTSTART:20261325", "DTSTART:20260230T100000Z", "DTSTART:99999999", "DTSTART:00000101",
        "DTSTART;VALUE=DATE:2026-12-25",
    ] {
        let found = read(&event(&format!("UID:x\nSUMMARY:x\n{start}")));
        assert_eq!((found.events.len(), found.broken, found.whole), (0, 1, true), "{start}");
    }
    let good = include_str!("../../tests/data/google.ics");
    let whole = read(good).events.len();
    assert_eq!(whole, 7);
    // Cut off anywhere: nothing panics, and nobody believes that it is all.
    for end in (0..good.len() - 15).step_by(37) {
        let end = good.floor_char_boundary(end);
        assert!(!read(&good[..end]).whole, "{end}");
    }
    // Lines missing anywhere.
    let lines: Vec<&str> = good.lines().collect();
    for gone in 0..lines.len() {
        let text: Vec<&str> = lines.iter().enumerate().filter(|(n, _)| *n != gone).map(|(_, l)| *l).collect();
        let found = read(&text.join("\n"));
        assert!(found.events.len() + 2 >= whole, "{}", lines[gone]);
        times(&found, seconds("2026-12-01T00:00:00Z"), seconds("2027-02-01T00:00:00Z"));
    }
    for junk in [
        "", "\n\n\n", "BEGIN", "BEGIN:VEVENT", "END:VEVENT\nEND:VCALENDAR", ":::", ";=:", " ", "\u{feff}", "BEGIN:VCALENDAR\nEND:VCALENDAR",
    ] {
        assert_eq!(read(junk).events.len(), 0);
    }
}

/// Everything that a stranger can write must end soon and stay small.
#[test]
fn hostile_files() {
    let (from, to) = (seconds("2026-12-25T00:00:00Z"), seconds("2027-01-08T00:00:00Z"));
    let start = Instant::now();
    for rule in [
        "FREQ=SECONDLY",
        "FREQ=SECONDLY;INTERVAL=2;COUNT=2000000000",
        "FREQ=SECONDLY;BYMONTH=2;BYMONTHDAY=30",
        "FREQ=SECONDLY;BYMONTH=2;BYMONTHDAY=29;BYHOUR=3;BYMINUTE=7;BYSECOND=59",
        "FREQ=MINUTELY;INTERVAL=999999999",
        "FREQ=YEARLY;INTERVAL=999999999999999999999",
        "FREQ=YEARLY;INTERVAL=2147483647;COUNT=2147483647",
        "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=31",
        "FREQ=DAILY;BYSETPOS=366;BYHOUR=1",
        "FREQ=YEARLY;BYDAY=MO,TU,WE,TH,FR,SA,SU;BYHOUR=0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23;BYMINUTE=0,1,2,3,4,5,6,7,8,9;\
         BYSECOND=0,1,2,3,4,5;BYSETPOS=-1",
    ] {
        for first in ["00010101T000000", "19700101T000000Z", "20261225T100000", "99900101T000000"] {
            let found = read(&event(&format!("UID:x\nSUMMARY:x\nDTSTART:{first}\nRRULE:{rule}")));
            // 2000 is what one event may give at most.
            assert!(times(&found, from, to).len() <= 2000, "{rule}");
        }
    }
    // Deep, long and endless.
    let deep = calendar(&"BEGIN:VEVENT\nBEGIN:VALARM\n".repeat(50_000));
    read(&deep);
    let deep = calendar(&format!("{}{}", "BEGIN:X\n".repeat(100_000), "END:X\n".repeat(100_000)));
    read(&deep);
    let long = event(&format!("UID:x\nDTSTART:20261225T100000Z\nATTACH:{}\nSUMMARY:{}", "A".repeat(5 << 20), "b".repeat(5 << 20)));
    let found = read(&long);
    assert!(found.events.len() == 1 && found.events[0].title.len() < 300);
    let dates = "20261225T100000Z,".repeat(200_000);
    let found =
        read(&event(&format!("UID:x\nSUMMARY:x\nDTSTART:20261225T100000Z\n{}", format!("RDATE:{}\n", &dates[..60_000]).repeat(50))));
    assert_eq!(times(&found, from, to).len(), 1);
    // A zone that changes its clock all the time.
    let zone = "BEGIN:VTIMEZONE\nTZID:Mad\nBEGIN:STANDARD\nDTSTART:19700101T000000\nTZOFFSETFROM:+0100\nTZOFFSETTO:+0200\nRRULE:FREQ=SECONDLY\nEND:STANDARD\n\
                END:VTIMEZONE\nBEGIN:VEVENT\nUID:x\nSUMMARY:x\nDTSTART;TZID=Mad:20261225T100000\nEND:VEVENT";
    assert_eq!(times(&read(&calendar(zone)), from, to).len(), 1);
    assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
}

/// Counting it to its end would take hours. It is there until the counting ended, and that is said.
#[test]
fn rules_that_cant_be_counted() {
    let found = read(&event("UID:x\nSUMMARY:x\nDTSTART:20261225T100000Z\nRRULE:FREQ=MINUTELY;COUNT=2000000000"));
    assert_eq!((found.events.len(), found.broken, found.whole), (1, 1, true));
    let found = read(&event("UID:x\nSUMMARY:x\nDTSTART:20261225T100000Z\nRRULE:FREQ=DAILY;COUNT=3000"));
    assert_eq!((found.broken, found.events[0].rule.as_ref().and_then(|r| r.until)), (0, Some(stamp("20350312T100000"))));
}

/// The zone is looked for once in a line, and not for each date of it.
#[test]
fn a_long_line_with_many_dates() {
    let line = format!("EXDATE;X={};TZID=Europe/Berlin:{}\n", "a".repeat(30_000), "20261226T100000,".repeat(2100));
    let start = Instant::now();
    let found = read(&event(&format!("UID:x\nSUMMARY:x\nDTSTART:20261225T100000Z\n{}", line.repeat(500))));
    assert!(found.whole && found.events.len() == 1);
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
}

/// Moved and deleted times, once for all events with this UID and whatever way they are written in.
#[test]
fn times_that_others_stand_in_for() {
    let inside = [
        "UID:a\nSUMMARY:Daily\nDTSTART;TZID=Europe/Berlin:20261221T100000\nDURATION:PT1H\nRRULE:FREQ=DAILY;COUNT=6",
        // In UTC, in the zone of the event, and only the day.
        "UID:a\nSUMMARY:One\nRECURRENCE-ID:20261222T090000Z\nDTSTART:20270101T090000Z",
        "UID:a\nSUMMARY:Two\nRECURRENCE-ID;TZID=Europe/Berlin:20261223T100000\nDTSTART:20270102T090000Z",
        "UID:a\nSUMMARY:Three\nRECURRENCE-ID;VALUE=DATE:20261224\nDTSTART:20270103T090000Z",
        // Another time of a day is another event.
        "UID:a\nSUMMARY:Four\nRECURRENCE-ID:20261225T080000Z\nDTSTART:20270104T090000Z",
        "UID:b\nSUMMARY:Whole\nDTSTART;VALUE=DATE:20261221\nRRULE:FREQ=DAILY;COUNT=3",
        "UID:b\nSUMMARY:Five\nRECURRENCE-ID:20261222T000000Z\nDTSTART;VALUE=DATE:20270105",
    ];
    let events: String = inside.iter().map(|e| format!("BEGIN:VEVENT\n{e}\nEND:VEVENT\n")).collect();
    let found = read(&calendar(&events));
    let (from, to) = (seconds("2026-12-01T00:00:00Z"), seconds("2027-02-01T00:00:00Z"));
    let of = |title: &str| {
        let mut days = vec![];
        for event in found.events.iter().filter(|e| &*e.title == title) {
            assert!(event.between(from, to, &mut Fuel(100_000), &mut |w| {
                days.push(berlin().to_datetime(jiff::Timestamp::from_second(w.from).unwrap()).day())
            }));
        }
        days
    };
    assert_eq!(of("Daily"), [21, 25, 26]);
    assert_eq!(of("Whole"), [21, 23]);
    assert_eq!([of("One"), of("Two"), of("Three"), of("Four"), of("Five")], [[1], [2], [3], [4], [5]]);
}

/// Beyond the limit for one event nothing is counted, also when dates of its own come after those of the rule.
#[test]
fn more_times_than_one_event_may_have() {
    let more: Vec<String> = (0..300).map(|n| format!("20261225T{:02}{:02}30Z", n / 60, n % 60)).collect();
    let found = read(&event(&format!("UID:x\nSUMMARY:x\nDTSTART:20261224T000000Z\nRRULE:FREQ=MINUTELY\nRDATE:{}", more.join(","))));
    let mut n = 0;
    let (from, to) = (seconds("2026-12-24T00:00:00Z"), seconds("2026-12-27T00:00:00Z"));
    assert!(!found.events[0].between(from, to, &mut Fuel(10_000_000), &mut |_| n += 1));
    assert_eq!(n, 2000);
}

#[test]
fn many_events_have_a_limit() {
    let mut text = String::from("BEGIN:VCALENDAR\n");
    for n in 0..120_000 {
        text += &format!(
            "BEGIN:VEVENT\nUID:{n}\nSUMMARY:Number {n}\nDTSTART:2026{:02}{:02}T100000Z\nRRULE:FREQ=DAILY\nEND:VEVENT\n",
            n % 12 + 1,
            n % 28 + 1
        );
    }
    text += "END:VCALENDAR\n";
    let mut budget = budget();
    let found = ics::read(text.as_bytes(), &berlin(), &mut budget).unwrap();
    assert!((1..=100_000).contains(&found.events.len()) && !found.whole, "{}", found.events.len());
    let size: usize = found.events.iter().map(|e| e.size()).sum();
    assert!(size < 70 << 20, "{size}");
}

/// How long a real calendar takes, and how much memory: with --release --ignored --nocapture.
#[test]
#[ignore = "only prints numbers"]
fn how_much_it_costs() {
    let memory = || {
        let text = std::fs::read_to_string("/proc/self/status").unwrap();
        text.lines().find_map(|l| l.strip_prefix("RssAnon:")).unwrap().trim().to_string()
    };
    let folder = Folder::new("large");
    for (name, count, files) in [("one file of 10,000", 10_000, 1), ("5,000 files", 5000, 5000), ("one file of 100,000", 100_000, 1)] {
        let events = |file: usize| {
            let one = |n: usize| {
                let (day, rule) = (n % 28 + 1, if n.is_multiple_of(10) { "RRULE:FREQ=WEEKLY;BYDAY=MO,WE\n" } else { "" });
                format!(
                    "BEGIN:VEVENT\nUID:{file}-{n}@made-up.example\nSUMMARY:Meeting number {n}\nLOCATION:Room {n}\nDTSTART;TZID=Europe/Berlin:20{:02}{:02}{day:02}T100000\n\
                     DTEND;TZID=Europe/Berlin:20{:02}{:02}{day:02}T110000\n{rule}DESCRIPTION:{}\nEND:VEVENT",
                    n % 20 + 10,
                    n % 12 + 1,
                    n % 20 + 10,
                    n % 12 + 1,
                    "Something to read. ".repeat(20),
                )
            };
            calendar(&(0..count / files).map(|n| one(file * 7 + n)).collect::<Vec<_>>().join("\n"))
        };
        let place = folder.0.join(name);
        (0..files).for_each(|f| drop(folder.file(&format!("{name}/{f}.ics"), &events(f))));
        let (before, sources) = (memory(), [Source::disk(place)]);
        let start = Instant::now();
        let shelf = Shelf::load(&sources, &folder.0, &berlin(), None);
        let read = start.elapsed();
        let start = Instant::now();
        let again = Shelf::load(&sources, &folder.0, &berlin(), Some(&shelf));
        let known = start.elapsed();
        let start = Instant::now();
        let mut found = 0;
        let missing = again.between(1_798_000_000_000, 1_799_209_600_000, |_, _, _, _| found += 1);
        assert_eq!(missing.is_empty(), found < DUES, "{missing:?}");
        let events: usize = shelf.calendars.iter().map(|c| c.events()).sum();
        println!(
            "{name}: {events} events, read in {read:?}, again {known:?}, two weeks {:?} with {found}, memory {before} before and {} after",
            start.elapsed(),
            memory()
        );
    }
}

/// All files of the folder in ICS, to compare with what tests/events.py says about them: ours is written beside each file.
#[test]
#[ignore = "needs a folder"]
fn other_calendars() {
    let (from, to) = (seconds("2018-01-01T00:00:00+01:00"), seconds("2028-01-01T00:00:00+01:00"));
    for file in std::fs::read_dir(std::env::var("ICS").expect("ICS=<folder>")).unwrap().flatten() {
        if file.path().extension().is_some_and(|e| e == "ics") {
            let found = ics::read(BufReader::new(std::fs::File::open(file.path()).unwrap()), &berlin(), &mut budget()).unwrap();
            let about = format!("# broken {}, whole {}\n", found.broken, found.whole);
            std::fs::write(file.path().with_extension("ours"), about + &times(&found, from, to).join("\n")).unwrap();
        }
    }
}
