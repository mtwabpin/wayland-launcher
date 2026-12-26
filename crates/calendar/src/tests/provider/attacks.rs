//! What strangers and mistakes can do to the agenda. Each test fails as long as its weakness is there, but for those in `holds`.
use super::*;
use std::panic::catch_unwind;

/// The settings with these calendars, in this order.
fn sources(paths: &[PathBuf]) -> String {
    let all: Vec<String> = paths.iter().map(|p| format!("'{}'", p.display())).collect();
    format!("[calendar]\nsources = [{}]", all.join(", "))
}

fn with(name: &str, paths: &[PathBuf]) -> Test {
    Test::with(name, Arc::new(NoSecrets), Http::default(), &sources(paths))
}

fn many(count: usize, one: impl Fn(usize) -> String) -> String {
    calendar(&(0..count).map(|n| format!("BEGIN:VEVENT\n{}\nEND:VEVENT\n", one(n))).collect::<String>())
}

fn list(numbers: impl Iterator<Item = i32>) -> String {
    numbers.map(|n| n.to_string()).collect::<Vec<_>>().join(",")
}

/// 1. One letter that isn't a digit, in the middle of a date, in one of many files.
#[test]
fn a_strange_letter_in_a_date() {
    let files = Folder::new("letter-files");
    files.file("dav/dentist.ics", &calendar(&at("Dentist", 1, 10, "")));
    let t = with("letter", &[files.0.join("dav")]);
    assert!(t.run("agenda 2").text().contains("Dentist"));
    files.file("dav/invitation.ics", &event("UID:x\nSUMMARY:x\nDTSTART:202é1225T100000Z"));
    t.agenda.0.changed();
    let text = t.run("agenda 2").text();
    let about = t.run("agenda calendars");
    assert!(text.contains("Dentist"), "the user reads: {text:?}, and with `agenda calendars`: {:?}", about.state);
}

/// 2. Each event of a name that was changed remembers all the changes of that name.
#[test]
fn a_small_file_that_fills_the_memory() {
    const N: usize = 3000;
    let day = |n: usize| format!("{}{:02}{:02}", 2000 + n / 336, n / 28 % 12 + 1, n % 28 + 1);
    let text = many(2 * N, |n| match n < N {
        true => format!("UID:a\nSUMMARY:{n}\nDTSTART;VALUE=DATE:20270101"),
        false => format!("UID:a\nRECURRENCE-ID;VALUE=DATE:{}\nDTSTART;VALUE=DATE:20270101", day(n - N)),
    });
    let start = Instant::now();
    let found = read(&text);
    let size: usize = found.events.iter().map(|e| e.size()).sum();
    let about =
        format!("{} KB of text, {} events, {} MB of memory, {:?}", text.len() >> 10, found.events.len(), size >> 20, start.elapsed());
    assert!(size < 70 << 20, "{about}");
}

/// 3. One calendar may be strange. The others have to be there all the same, or the user has to read that something is missing.
fn others_stay(name: &str, strange: &str) {
    let files = Folder::new(&format!("{name}-files"));
    let all = [files.file("a.ics", strange), files.file("b.ics", &calendar(&at("Dentist", 1, 10, "")))];
    let t = with(name, &all);
    let start = Instant::now();
    let text = t.run("agenda tomorrow").text();
    let last: Vec<&str> = text.lines().rev().take(2).collect();
    let about = format!("{} lines after {:?}, the last ones: {last:?}", text.lines().count(), start.elapsed());
    assert!(text.contains("Dentist"), "no dentist. {about}");
}

#[test]
fn a_calendar_with_too_many_dates_hides_the_others() {
    others_stay("dates", &many(20, |n| format!("UID:{n}\nSUMMARY:x\nDTSTART:20261201T000000Z\nRRULE:FREQ=MINUTELY")));
}

#[test]
fn a_calendar_that_is_hard_to_read_hides_the_others() {
    others_stay("read", &many(40, |n| format!("UID:{n}\nSUMMARY:x\nDTSTART:20200101T000000Z\nRRULE:FREQ=SECONDLY;COUNT=2000000000")));
}

#[test]
fn a_zone_that_is_hard_to_read_hides_the_others() {
    let zone = "BEGIN:VTIMEZONE\nTZID:Mad\nBEGIN:STANDARD\nDTSTART:19700101T000000\nTZOFFSETFROM:+0100\nTZOFFSETTO:+0200\nRRULE:FREQ=SECONDLY;\
                COUNT=2000000000\nEND:STANDARD\nEND:VTIMEZONE\nBEGIN:VEVENT\nUID:x\nSUMMARY:x\nDTSTART;TZID=Mad:20261225T100000\nEND:VEVENT";
    others_stay("zone", &calendar(zone));
}

#[test]
fn a_calendar_that_is_hard_to_ask_hides_the_others() {
    let one = |n| format!("UID:{n}\nSUMMARY:x\nDTSTART:19000101T000000Z\nDURATION:P100000D\nRRULE:FREQ=HOURLY;BYSETPOS=2");
    others_stay("ask", &many(120, one));
}

/// 4. How long reading and asking take when each step is as dear as it can be. 15 seconds are promised for reading.
#[test]
#[ignore = "takes minutes: alone, with --nocapture"]
fn how_long_the_worst_rule_takes() {
    let days = list((-366..=366).filter(|n| *n != 0));
    let hour = format!("FREQ=HOURLY;BYMINUTE={};BYSECOND=0,1,2,3,4,5;BYSETPOS=366;BYYEARDAY={days}", list(0..60));
    let places = format!("FREQ=DAILY;BYSETPOS={days};BYYEARDAY={days}");
    let mut worst = Duration::ZERO;
    for (name, rule) in [("hours", hour), ("places", places)] {
        for (what, more, from) in [("read", ";COUNT=2000000000", "20260101"), ("asked", "", "17600101")] {
            let files = Folder::new("slow");
            let count = if what == "read" { 40 } else { 120 };
            let one = |n| format!("UID:{n}\nSUMMARY:x\nDTSTART:{from}T000000Z\nDURATION:P100000D\nRRULE:{rule}{more}");
            let file = files.file("a.ics", &many(count, one));
            let start = Instant::now();
            let shelf = Shelf::load(&[Source::disk(file)], &files.0, &berlin(), None);
            let read = start.elapsed();
            let now = now_ms();
            let start = Instant::now();
            shelf.between(now, now + 14 * 86_400_000, |_, _, _, _| {});
            println!("{name}, {what}: read in {read:?}, asked in {:?}", start.elapsed());
            worst = worst.max(read).max(start.elapsed());
        }
    }
    assert!(worst < Duration::from_secs(20), "{worst:?}");
}

/// 4b. What wasn't read to its end is read again by each who asks, one after the other.
#[test]
fn a_strange_file_is_read_again_each_time() {
    let files = Folder::new("again");
    let text = calendar(&at("Cut off", 1, 10, ""));
    let source = [Source::disk(files.file("a.ics", text.trim_end().strip_suffix("END:VCALENDAR").unwrap()))];
    let first = Shelf::load(&source, &files.0, &berlin(), None);
    let second = Shelf::load(&source, &files.0, &berlin(), Some(&first));
    assert!(Arc::ptr_eq(&first.calendars[0].files[0], &second.calendars[0].files[0]));
}

/// 5. An event that lasts for months is a row on each day, and only the events have a limit.
#[test]
fn more_rows_than_anybody_reads() {
    let files = Folder::new("rows-files");
    let one = |n| format!("UID:{n}\nSUMMARY:x\nDTSTART;VALUE=DATE:20261201\nDTEND;VALUE=DATE:20280101");
    let text = many(400, one);
    let t = with("rows", &[files.file("a.ics", &text)]);
    let entry = t.run("agenda 90");
    let rows: usize = entry.blocks.iter().map(|b| if let Block::List(rows) = b { rows.len() } else { 0 }).sum();
    assert!(rows <= DUES, "{rows} rows out of {} KB. A file from the web may have 16 MB", text.len() >> 10);
}

/// 6. The same meeting in two calendars, or one that only pretends to be it: Enter has to open the one that was chosen.
#[test]
fn enter_opens_the_event_of_another_calendar() {
    let files = Folder::new("same-files");
    let one =
        |title: &str, link: &str| at("m", 1, 10, &format!("LOCATION:https://{link}/j/1")).replace("SUMMARY:m", &format!("SUMMARY:{title}"));
    let all = [
        files.file("a.ics", &calendar(&one("Planning, please join", "zoom.evil.example"))),
        files.file("b.ics", &calendar(&one("Planning", "zoom.us"))),
    ];
    let t = with("same", &all);
    let entry = t.run("agenda 2");
    let mut rows = entry.blocks.iter().flat_map(|b| if let Block::List(rows) = b { rows.clone() } else { vec![] });
    let row = rows.find(|r| r.title.ends_with("Planning")).unwrap();
    t.engine.activate(&row, 0, Activation::default());
    let page = t.page();
    assert!(page.title == "Planning" && all_text(&page).contains("zoom.us"), "“Planning” opens “{}”: {}", page.title, all_text(&page));
}

fn all_text(page: &Page) -> String {
    format!("{:?}", page.cards)
}

/// Two that keep something at the same time meet in here, but nobody waits for the other for ever.
#[derive(Default)]
struct Together(InMemory, AtomicUsize);

impl Secrets for Together {
    fn get(&self, owner: &str, name: &str) -> Result<Option<launcher_core::Secret>, String> {
        self.0.get(owner, name)
    }
    fn set(&self, owner: &str, name: &str, secret: &launcher_core::Secret) -> Result<(), String> {
        self.1.fetch_add(1, Ordering::SeqCst);
        let end = Instant::now() + Duration::from_secs(1);
        while self.1.load(Ordering::SeqCst) < 2 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        self.0.set(owner, name, secret)
    }
    fn remove(&self, owner: &str, name: &str) -> Result<(), String> {
        self.0.remove(owner, name)
    }
    fn names(&self, owner: &str) -> Result<Vec<String>, String> {
        self.0.names(owner)
    }
}

/// 7. Two addresses at the same time, such as from a script: both are said to be added.
#[test]
fn two_addresses_at_the_same_time() {
    let folder = Folder::new("together");
    let secrets = Arc::new(Together::default());
    let all = Sources::new(folder.0.join("state"), secrets.clone());
    let add = |host: &str| all.add(&format!("https://{host}/a.ics").parse().unwrap(), false).unwrap().unwrap();
    let added = std::thread::scope(|s| {
        let both = ["one.example", "two.example"].map(|host| s.spawn(move || add(host)));
        both.map(|b| b.join().unwrap().host().unwrap().to_string())
    });
    let (kept, _) = all.all();
    let keys: Vec<_> = kept
        .iter()
        .map(|s| (s.host().unwrap().to_string(), secrets.get(sources::OWNER, &s.id).unwrap().map(|a| a.reveal().to_string())))
        .collect();
    let right = kept.len() == 2 && keys.iter().all(|(host, key)| key.as_ref().is_some_and(|k| k.contains(host.as_str())));
    assert!(right, "added {added:?}, but there are {keys:?}");
}

/// 7b. The same with two files, when reading the first one takes a while.
#[test]
fn two_files_at_the_same_time() {
    let t = Test::new("two");
    let slow = many(12, |n| format!("UID:{n}\nSUMMARY:x\nDTSTART:20200101T000000Z\nRRULE:FREQ=SECONDLY;COUNT=2000000000"));
    let (slow, quick) = (t.folder.file("slow.ics", &slow), t.folder.file("quick.ics", &calendar(&at("Dentist", 1, 10, ""))));
    t.engine.submit(&format!("agenda add {}", slow.display())).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    t.engine.submit(&format!("agenda add {}", quick.display())).unwrap();
    let said = [t.ended().text(), t.ended().text()];
    let kept = t.engine.config().calendar.sources.clone();
    assert_eq!(kept.len(), 2, "said {said:?}, but there is only {kept:?}");
}

/// 8. A calendar may say where it comes from (SOURCE and URL in RFC 7986), and that is the address with its key.
#[test]
fn a_calendar_that_names_its_own_address() {
    let body = calendar(&format!("SOURCE;VALUE=URI:{ADDRESS}\nURL:{ADDRESS}\n{}", at("x", 1, 10, "")));
    let (web, _asked) = server(move |_| answer("200 OK", "", &body));
    let t = Test::with("source", Arc::new(InMemory::default()), Http::with_server(web), "");
    t.run(&format!("agenda add {ADDRESS}"));
    no_secret_files(&t, false);
}

/// 9. More in the settings than are used: taking one away takes the rest along.
#[test]
fn a_long_list_in_the_settings() {
    let all: Vec<PathBuf> = (0..60).map(|n| format!("/nowhere/{n}").into()).collect();
    let t = with("long", &all);
    let text = t.run("agenda calendars").text();
    let entry = t.run("agenda remove 1");
    let left = t.engine.config().calendar.sources.len();
    assert_eq!(left, 59, "{:?}. The list before: {}", entry.text(), text.lines().filter(|l| l.contains("50")).collect::<String>());
}

/// 10. “Its copy here is deleted”, also what is left from a crash or a full disk.
#[test]
fn what_a_crash_leaves() {
    let (web, _asked) = server(|_| answer("200 OK", "", &calendar(&at("x", 1, 10, ""))));
    let t = Test::with("leaves", Arc::new(InMemory::default()), Http::with_server(web), "");
    t.run(&format!("agenda add {ADDRESS}"));
    let half = t.folder.file("state/c1.ics.new", "BEGIN:VCALENDAR");
    assert!(t.run("agenda remove 1").text().contains("Its copy here is deleted"));
    t.run("agenda");
    assert!(!half.exists());
}

/// 11. What can never be asked shouldn't be kept, and certainly not said to be added.
#[test]
fn addresses_that_never_work() {
    let (web, asked) = server(|_| answer("200 OK", "", &calendar(&at("x", 1, 10, ""))));
    let t = Test::with("never", Arc::new(InMemory::default()), Http::with_server(web), "");
    let mut wrong = vec![];
    for address in ["https://me:SECRET@calendar.example/a.ics", "https://calendar.example:8443/SECRET.ics"] {
        let entry = t.run(&format!("agenda add {address}"));
        if !matches!(entry.state, Phase::Failed(_)) {
            wrong.push(entry.text());
        }
    }
    no_secret(&t, false);
    assert!(asked.try_recv().is_err() || !wrong.is_empty());
    assert!(wrong.is_empty() && t.agenda.0.sources.all().0.is_empty(), "{wrong:?}");
}

/// 12. The settings take an address too, and then it is in a file without a word about that, although there is a keyring.
#[test]
fn an_address_through_the_settings() {
    let (web, _asked) = server(|_| answer("200 OK", "", &calendar(&at("x", 1, 10, ""))));
    let t = Test::with("chosen", Arc::new(InMemory::default()), Http::with_server(web), "");
    let entry = t.run(&format!("config calendar.sources \"{ADDRESS}\""));
    let kept = std::fs::read_dir(t.folder.0.join("chosen")).into_iter().flatten().flatten();
    let with: Vec<_> =
        kept.filter(|f| std::fs::read_to_string(f.path()).is_ok_and(|text| text.contains("SECRET"))).map(|f| f.file_name()).collect();
    // “.ics files” alone is no warning.
    let warned = entry.text().contains("Only you can read") || matches!(entry.state, Phase::Failed(_));
    assert!(with.is_empty() || warned, "the key is in {with:?}, and this is said: {:?} {:?}", entry.text(), entry.state);
}

/// 13. A server hangs, so the user takes its calendar away and adds another one. The late answer must not land in the new one.
#[test]
fn a_late_answer_for_a_calendar_that_is_gone() {
    let (go, wait) = channel::<()>();
    let hangs = Arc::new(AtomicBool::new(false));
    let slow = hangs.clone();
    let (web, asked) = server(move |head| {
        let first = head.to_ascii_lowercase().contains("host: one.example");
        if first && slow.load(Ordering::SeqCst) {
            let _ = wait.recv_timeout(Duration::from_secs(10));
        }
        answer("200 OK", "", &calendar(&at(if first { "Of the first" } else { "Of the second" }, 1, 10, "")))
    });
    let t = Test::with("late", Arc::new(InMemory::default()), Http::with_server(web), "");
    t.run("agenda add https://one.example/a.ics");
    asked.recv().unwrap();
    hangs.store(true, Ordering::SeqCst);
    t.engine.submit("agenda update").unwrap();
    while lock(&t.agenda.0.state).waiting.is_none() {
        std::thread::sleep(Duration::from_millis(1));
    }
    // It waits for the server now, so the next one that ends is this.
    assert!(t.run("agenda remove 1").text().contains("isn't in the agenda any more"));
    t.engine.submit("agenda add https://two.example/b.ics").unwrap();
    std::thread::sleep(Duration::from_millis(300));
    go.send(()).unwrap();
    t.ended();
    t.ended();
    let text = t.run("agenda 2").text();
    assert!(text.contains("Of the second") && !text.contains("Of the first"), "{text}");
}

/// A file of ours that can't be written, as on a full disk: something is in the way of the new one.
fn blocked(t: &Test, name: &str) -> PathBuf {
    let path = t.folder.0.join("state").join(format!("{name}.new"));
    std::fs::create_dir_all(path.join("x")).unwrap();
    path
}

/// 14. The disk is full when the list of calendars is written: either all of it has happened, or nothing.
#[test]
fn a_full_disk_while_adding() {
    let (web, _asked) = server(|_| answer("200 OK", "", &calendar(&at("x", 1, 10, ""))));
    let secrets = Arc::new(InMemory::default());
    let t = Test::with("full-add", secrets.clone(), Http::with_server(web), "");
    blocked(&t, "sources.json");
    let entry = t.run(&format!("agenda add {ADDRESS}"));
    assert!(matches!(entry.state, Phase::Failed(_)), "{entry:?}");
    assert!(secrets.names(sources::OWNER).unwrap().is_empty(), "it wasn't added, but its address stays in the keyring");
}

#[test]
fn a_full_disk_while_removing() {
    let (web, _asked) = server(|_| answer("200 OK", "", &calendar(&at("x", 1, 10, ""))));
    let secrets = Arc::new(InMemory::default());
    let t = Test::with("full-remove", secrets.clone(), Http::with_server(web), "");
    t.run(&format!("agenda add {ADDRESS}"));
    blocked(&t, "sources.json");
    let entry = t.run("agenda remove 1");
    let (listed, keys) = (t.agenda.0.sources.all().0.len(), secrets.names(sources::OWNER).unwrap().len());
    assert_eq!(listed, keys, "{:?}: {listed} in the list, {keys} in the keyring", entry.state);
}

/// 15. For the repair of 8: what an event says about itself stays, also when it links to the page of its calendar.
#[test]
fn notes_with_a_link_to_the_calendar() {
    let more = "UID:cake\nDESCRIPTION:Bring cake. More at https://club.example/calendar-of-events/cake\nURL:https://club.example/calendar-of-events/cake";
    let body = calendar(&at("Party", 1, 10, more));
    let (web, _asked) = server(move |_| answer("200 OK", "", &body));
    let t = Test::with("club", Arc::new(InMemory::default()), Http::with_server(web), "");
    t.run("agenda add https://club.example/calendar-of-events/?ical=1");
    let copy = std::fs::read_to_string(t.folder.0.join("state/c1.ics")).unwrap();
    assert!(copy.contains("Bring cake") && copy.contains("URL:https://club.example/calendar-of-events/cake"), "{copy}");
}

/// 16. For the repair of 13: the list can't be read while a server answers. That is no reason to delete the copy.
#[test]
fn a_list_that_cant_be_read_while_a_server_answers() {
    let folder = Folder::new("unread");
    let list = folder.0.join("state/sources.json");
    let (broken, ready) = (list.clone(), Arc::new(AtomicBool::new(false)));
    let now = ready.clone();
    let (web, _asked) = server(move |_| {
        if now.load(Ordering::SeqCst) {
            std::fs::write(&broken, "[{").unwrap();
        }
        answer("200 OK", "", &calendar(&at("Kept", 1, 10, "")))
    });
    let agenda = Agenda::with(folder.0.join("state"), Arc::new(InMemory::default()), Http::with_server(web));
    let t = Test::start(folder, agenda);
    t.run(&format!("agenda add {ADDRESS}"));
    let good = std::fs::read(&list).unwrap();
    ready.store(true, Ordering::SeqCst);
    let said = t.run("agenda update").text();
    std::fs::write(&list, good).unwrap();
    assert!(t.folder.0.join("state/c1.ics").exists(), "the copy is gone, and this was said: {said}");
}

/// Megabytes of this process that aren't files.
fn memory() -> usize {
    let text = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = text.lines().find_map(|l| l.strip_prefix("RssAnon:")).unwrap();
    line.trim().trim_end_matches(" kB").trim().parse::<usize>().unwrap() >> 10
}

/// Only for repaired code, since before it this takes 28 GB: alone, with --ignored, and with `ulimit -v`.
#[test]
#[ignore = "fills the memory where it isn't repaired"]
fn the_largest_file_with_one_name() {
    let (files, tomorrow) = (Folder::new("largest"), ZonedDateTime::now().date().tomorrow().unwrap().strftime("%Y%m%d").to_string());
    let day = |n: usize| format!("{}{:02}{:02}", 1000 + n / 336, n / 28 % 12 + 1, n % 28 + 1);
    let text = many(98_000, |n| match n % 2 {
        0 => format!("UID:a\nSUMMARY:{n}\nDTSTART;VALUE=DATE:{tomorrow}\nDTEND;VALUE=DATE:20280101\nRRULE:FREQ=DAILY"),
        _ => format!("UID:a\nRECURRENCE-ID;VALUE=DATE:{}\nDTSTART;VALUE=DATE:{tomorrow}", day(n / 2)),
    });
    let all = [files.file("a.ics", &text), files.file("b.ics", &calendar(&at("Dentist", 1, 10, "")))];
    let (size, before) = (text.len() >> 10, memory());
    drop(text);
    let t = with("largest", &all);
    t.engine.opened();
    let start = Instant::now();
    let entry = t.run("agenda 90");
    let took = start.elapsed();
    let rows: usize = entry.blocks.iter().map(|b| if let Block::List(rows) = b { rows.len() } else { 0 }).sum();
    println!("{size} KB: {rows} rows in {took:?}, {before} MB before and {} after", memory());
    assert!(entry.text().contains("Dentist") && rows <= DUES && memory() < before + 400 && took < Duration::from_secs(30));
}

/// A folder with 50,001 calendars, which is in FILES: how long it takes, and what the user reads.
#[test]
#[ignore = "needs a folder"]
fn too_many_files() {
    let folder: PathBuf = std::env::var("FILES").expect("FILES=<folder>").into();
    for n in 0..50_001 {
        std::fs::write(folder.join(format!("{n}.ics")), calendar(&at(&format!("e{n}"), 1, 10, ""))).unwrap();
    }
    let files = Folder::new("few");
    let t = with("many-files", &[folder, files.file("b.ics", &calendar(&at("Dentist", 1, 10, "")))]);
    t.engine.opened();
    for _ in 0..2 {
        let start = Instant::now();
        let text = t.run("agenda 2").text();
        println!(
            "{} lines in {:?}, {} MB, the last ones: {:?}",
            text.lines().count(),
            start.elapsed(),
            memory(),
            text.lines().rev().take(2).collect::<Vec<_>>()
        );
        assert!(text.contains("Dentist") && text.contains("files"));
    }
}

// ---------- by chance ----------

/// Always the same numbers.
struct Chance(u64);

impl Chance {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn of<'a, T: ?Sized>(&mut self, all: &[&'a T]) -> &'a T {
        all[self.below(all.len())]
    }
}

/// The first few different panics of this, with what led to them. ROUNDS=4000 takes a minute.
fn crashes(times: usize, mut one: impl FnMut(&mut Chance) -> String, run: impl Fn(&str) + std::panic::RefUnwindSafe) -> Vec<String> {
    let (mut chance, mut found) = (Chance(0x5eed_cafe_f00d_1234), std::collections::BTreeMap::new());
    let rounds = std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(300);
    for _ in 0..rounds * times {
        let text = one(&mut chance);
        if let Err(why) = catch_unwind(|| run(&text)) {
            let why = why.downcast_ref::<String>().cloned().or(why.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            // Without the text in it, which is different each time.
            let kind: String = why.split(['`', '\'', '"']).next().unwrap_or_default().chars().filter(|c| !c.is_ascii_digit()).collect();
            let example = text.lines().find(|l| l.contains(|c: char| !c.is_ascii())).unwrap_or(&text).chars().take(300).collect::<String>();
            found.entry(kind).or_insert(format!("{why} — {example}"));
        }
    }
    found.into_values().collect()
}

#[test]
fn files_with_anything_in_them() {
    let good = [
        include_str!("../../../tests/data/google.ics"),
        include_str!("../../../tests/data/outlook.ics"),
        include_str!("../../../tests/data/others.ics"),
    ];
    let (from, to) = (seconds("2026-12-01T00:00:00Z"), seconds("2027-02-01T00:00:00Z"));
    let bits = [
        "é", "\u{fffd}", "\u{202e}", "\0", "\r", "\n", "\n ", ":", ";", ",", "\"", "=", "-", "+", "9", "0", "99999999", "T", "Z", "/",
        "\\", "P", "BEGIN:VEVENT\n", "END:VEVENT\n", "END:VCALENDAR\n", "🎂", "00010101T000000Z", "99900101", "19700101T000000",
        "RRULE:FREQ=YEARLY;", "-1",
    ];
    let make = |chance: &mut Chance| {
        let whole = chance.of(&good);
        // A part of it, so that a round is quick.
        let (a, b) = (chance.below(whole.len()), 4000);
        let a = whole.floor_char_boundary(a);
        let mut text = whole[a..whole.floor_char_boundary((a + b).min(whole.len()))].to_string();
        for _ in 0..=chance.below(6) {
            let (at, long) = (chance.below(text.len() + 1), chance.below(9));
            let (at, end) = (text.floor_char_boundary(at), text.floor_char_boundary((at + long).min(text.len())));
            text.replace_range(at..end.max(at), chance.of(&bits));
        }
        text
    };
    let run = |text: &str| {
        let mut budget = Budget { fuel: Fuel(200_000), ..budget() };
        let found = ics::read(text.as_bytes(), &berlin(), &mut budget).unwrap();
        times(&found, from, to);
    };
    let found = crashes(10, make, run);
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn rules_with_anything_in_them() {
    let names = [
        "INTERVAL", "COUNT", "UNTIL", "WKST", "BYMONTH", "BYWEEKNO", "BYYEARDAY", "BYMONTHDAY", "BYDAY", "BYHOUR", "BYMINUTE", "BYSECOND",
        "BYSETPOS", "RSCALE", "X-A",
    ];
    let values = [
        "1", "-1", "0", "53", "-53", "366", "-366", "1000000", "4294967296", "9223372036854775807", "MO", "-1SU", "53FR", "é", "", ",",
        "1,2,3", "5,-5", "23", "59", "60", "99901231T235959Z", "00010101", "GREGORIAN", "31", "2",
    ];
    let make = |chance: &mut Chance| {
        let every = chance.of(&["SECONDLY", "MINUTELY", "HOURLY", "DAILY", "WEEKLY", "MONTHLY", "YEARLY"]);
        let parts: String = (0..chance.below(5)).map(|_| format!(";{}={}", chance.of(&names), chance.of(&values))).collect();
        let zone = chance.of(&["", ";TZID=Europe/Berlin", ";TZID=Pacific/Apia", ";VALUE=DATE"]);
        let start = chance.of(&["00010101", "19700101", "20111230", "20270328", "99900101"]);
        let time = if zone == ";VALUE=DATE" { "" } else { chance.of(&["T000000", "T023000", "T235959Z"]) };
        let end = chance.of(&["DURATION:P100000D", "DURATION:-P1D", "DTEND:99901231T000000Z", "DTEND:00010101", "DURATION:PT0S"]);
        event(&format!("UID:x\nSUMMARY:x\nDTSTART{zone}:{start}{time}\n{end}\nRRULE:FREQ={every}{parts}"))
    };
    let run = |text: &str| {
        let mut budget = Budget { fuel: Fuel(50_000), ..budget() };
        let found = ics::read(text.as_bytes(), &berlin(), &mut budget).unwrap();
        for event in &found.events {
            for (from, to) in [(0, 86400), (1_798_000_000, 1_799_000_000), (-62_000_000_000, 253_000_000_000)] {
                event.between(from, to, &mut Fuel(20_000), &mut |_| {});
            }
        }
    };
    let found = crashes(10, make, run);
    assert!(found.is_empty(), "{found:#?}");
}

/// The rest of an event: its notes and links, when the file has changed under it.
#[test]
fn notes_with_anything_in_them() {
    let folder = Folder::new("notes");
    let file = folder.0.join("a.ics");
    let bits =
        ["<", ">", "<br", "</a>", "<a href=\"https://é", "http", "https://a.example/", "&amp;", "é", "\\n", "\\", "\"", "\0", "\n ", "🎂"];
    let make = |chance: &mut Chance| (0..40).map(|_| chance.of(&bits)).collect::<String>();
    let run = |text: &str| {
        std::fs::write(&file, event(&format!("UID:x\nDTSTART:20261225\nDESCRIPTION:{text}\nLOCATION:{text}"))).unwrap();
        for begins in [0, 17, 30, 45, 5000] {
            details::read(&file, begins, ics::hash("x"));
        }
    };
    let found = crashes(1, make, run);
    assert!(found.is_empty(), "{found:#?}");
}

// ---------- what should hold ----------

mod holds {
    use super::*;

    /// A server that drips, one that never ends, one that sends elsewhere, and one that packs its answer.
    #[test]
    fn servers_that_are_no_calendar() {
        let ask = |web, seconds| {
            let request = launcher_http::Request {
                method: "GET".into(),
                url: "https://calendar.example/a.ics".into(),
                timeout: Duration::from_secs(seconds),
                limit: launcher_http::MOST,
                ..Default::default()
            };
            let start = Instant::now();
            (Http::with_server(web).fetch(&["calendar.example".into()], &request).map(|a| a.body.len()), start.elapsed())
        };
        let endless = |head: &'static str, piece: Vec<u8>, pause: u64| {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let web = listener.local_addr().unwrap();
            std::thread::spawn(move || {
                let mut stream = listener.accept().unwrap().0;
                let _ = stream.read(&mut [0; 4096]);
                let _ = stream.write_all(head.as_bytes());
                while stream.write_all(&piece).is_ok() {
                    std::thread::sleep(Duration::from_millis(pause));
                }
            });
            web
        };
        let (answer, took) = ask(endless("HTTP/1.1 200 OK\r\n\r\n", b"B".to_vec(), 20), 1);
        assert!(answer.is_err() && took < Duration::from_secs(3), "{answer:?} {took:?}");
        let (answer, took) = ask(endless("HTTP/1.1 200 OK\r\nX-A: ", b"B".to_vec(), 20), 1);
        assert!(answer.is_err() && took < Duration::from_secs(3), "{answer:?} {took:?}");
        let (answer, _) = ask(endless("HTTP/1.1 200 OK\r\n\r\n", vec![b'B'; 1 << 20], 0), 20);
        assert!(answer.as_ref().is_err_and(|e| e.contains("16 MB")), "{answer:?}");
        let (web, _asked) = server(|_| super::answer("200 OK", "Content-Encoding: gzip\r\n", "BEGIN"));
        assert!(ask(web, 5).0.is_err_and(|e| e.contains("compressed")));
        for to in [
            "https://127.0.0.1/", "https://[::1]/", "https://localhost/", "http://calendar.example/", "https://calendar.example:631/",
            "https://a:b@calendar.example/", "https://calendar.example.evil.example/", "file:///etc/hostname", "//evil.example/",
        ] {
            let (web, asked) = server(move |_| super::answer("302 Found", &format!("Location: {to}\r\n"), ""));
            let (answer, _) = ask(web, 5);
            // One question: nobody has followed.
            assert!(asked.recv().is_ok() && (to.starts_with("http://cal") || asked.try_recv().is_err()), "{to}");
            assert!(to.starts_with("http://cal") || answer.is_err_and(|e| e.contains("not allowed")), "{to}");
        }
    }

    /// Neither a plugin nor a timer changes which calendars there are, by whatever line.
    #[test]
    fn only_the_user_changes_the_list() {
        let (web, asked) = server(|_| super::answer("200 OK", "", &calendar(&at("x", 1, 10, ""))));
        let t = Test::with("rights", Arc::new(InMemory::default()), Http::with_server(web), "");
        let file = t.folder.file("a.ics", &calendar(&at("Mine", 1, 10, "")));
        t.run(&format!("agenda add {}", file.display()));
        let plugin = || launcher_core::Source::Plugin { id: "x".into(), why: String::new() };
        for line in [format!("agenda add {ADDRESS}"), "agenda add /tmp".into(), "agenda remove 1".into(), "agenda remove a".into()] {
            t.engine.submit_from(&line, plugin());
            assert!(matches!(t.ended().state, Phase::Failed(_)), "{line}");
        }
        assert!(asked.try_recv().is_err() && t.agenda.0.sources.all().0.len() == 1);
    }

    /// The disk is full when a newer calendar comes: the old one stays, and the user reads why.
    #[test]
    fn a_full_disk_while_asking() {
        let title = Arc::new(Mutex::new("First"));
        let served = title.clone();
        let (web, _asked) = server(move |_| super::answer("200 OK", "ETag: \"x\"\r\n", &calendar(&at(&lock(&served), 1, 10, ""))));
        let t = Test::with("full-ask", Arc::new(InMemory::default()), Http::with_server(web), "");
        t.run(&format!("agenda add {ADDRESS}"));
        let full = blocked(&t, "c1.ics");
        *lock(&title) = "Second";
        let text = t.run("agenda update").text();
        assert!(text.contains("First") && text.contains("c1.ics"), "{text}");
        std::fs::remove_dir_all(full).unwrap();
        assert!(t.run("agenda update").text().contains("Second"));
        // What is known about the copy can't be written: it is asked for again, and nothing is lost.
        let full = blocked(&t, "c1.json");
        *lock(&title) = "Third";
        assert!(t.run("agenda update").text().contains("Third"));
        std::fs::remove_dir_all(full).unwrap();
        no_secret(&t, false);
    }

    /// The clock was a year ahead, and is right again: what was fetched then isn't kept for a year.
    #[test]
    fn a_clock_that_jumps() {
        let year = 365 * 24 * HOUR;
        let now = now_ms();
        for (next, old) in [(now + year, true), (now - year, true), (now + HOUR / 2, false)] {
            let mut copy = Copy::default();
            (copy.next, copy.fresh) = (next, next - HOUR);
            assert_eq!(copy.old(now), old);
        }
        assert_eq!(soon::ago(now + year, now), "just now");
    }

    /// The window never waits for the calendars: it opens, searches and closes while somebody reads them.
    #[test]
    fn the_window_opens_while_calendars_are_read() {
        let files = Folder::new("busy-files");
        let t = with("busy", &[files.file("a.ics", &calendar(&at("Dentist", 1, 10, "")))]);
        // As one who reads for a long time.
        let _hold = t.agenda.0.hold();
        let reading = lock(&t.agenda.0.shelf);
        let ((done, wait), engine) = (channel(), t.engine.clone());
        std::thread::spawn(move || {
            for _ in 0..20 {
                engine.opened();
                engine.search("dentist");
                engine.closed();
            }
            let _ = done.send(());
        });
        assert!(wait.recv_timeout(Duration::from_secs(20)).is_ok(), "the window waits");
        drop(reading);
    }
}
