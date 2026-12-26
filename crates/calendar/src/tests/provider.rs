//! The provider as the window uses it, through a real engine.
use super::*;
use crate::web::HOUR;
use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, channel};

mod attacks;

/// Another part of the launcher, with a todo and a reminder.
#[derive(Default)]
struct Other(Mutex<Vec<Due>>, AtomicUsize);

impl Provider for Other {
    fn id(&self) -> &str {
        "other"
    }
    fn due(&self, from: i64, to: i64) -> Vec<Due> {
        let now = now_ms();
        let on = |d: &&Due| (from..to).contains(&d.from) || (d.kind == DueKind::Todo && d.from < now && (from..to).contains(&now));
        lock(&self.0).iter().filter(on).cloned().collect()
    }
    fn activate(&self, _: &Value, _: &Activation) -> Result<After, String> {
        self.1.fetch_add(1, Ordering::Relaxed);
        Ok(After::Stay)
    }
}

struct Test {
    engine: Arc<Engine>,
    events: async_channel::Receiver<Event>,
    agenda: Arc<Agenda>,
    other: Arc<Other>,
    store: Arc<Memory>,
    folder: Folder,
}

impl Test {
    fn new(name: &str) -> Test {
        Test::with(name, Arc::new(NoSecrets), Http::default(), "")
    }

    /// `settings` is what config.toml has.
    fn with(name: &str, secrets: Arc<dyn Secrets>, http: Http, settings: &str) -> Test {
        let folder = Folder::new(name);
        folder.file("config/config.toml", settings);
        let agenda = Agenda::with(folder.0.join("state"), secrets, http);
        Test::start(folder, agenda)
    }

    fn start(folder: Folder, agenda: Agenda) -> Test {
        let (agenda, other) = (Arc::new(agenda), Arc::new(Other::default()));
        let commands = Commands::new(Settings::new(vec![folder.0.join("config")], folder.0.join("chosen")));
        let (config, store) = (commands.config(), Arc::new(Memory::default()));
        let (engine, events) = Engine::new(config, store.clone(), vec![Arc::new(commands), agenda.clone(), other.clone()]);
        Test { engine, events, agenda, other, store, folder }
    }

    /// The next event that this finds something in.
    fn wait<T>(&self, mut find: impl FnMut(Event) -> Option<T>) -> T {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            match self.events.try_recv() {
                Ok(event) => {
                    if let Some(found) = find(event) {
                        return found;
                    }
                }
                Err(_) => {
                    assert!(Instant::now() < end, "nothing came");
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        }
    }

    /// Run a line and wait for its end.
    fn run(&self, line: &str) -> Entry {
        self.engine.submit(line).unwrap();
        self.ended()
    }

    /// The next entry that ends, whichever it is.
    fn ended(&self) -> Entry {
        self.wait(|event| match event {
            Event::Entry(e) if e.state != Phase::Running => Some((*e).clone()),
            _ => None,
        })
    }

    fn page(&self) -> Page {
        self.wait(|event| if let Event::Page(page) = event { Some((*page).clone()) } else { None })
    }

    /// `agenda page`, whose entry ends after the page is there.
    fn show(&self) -> Page {
        self.engine.submit("agenda page").unwrap();
        let page = self.page();
        self.ended();
        page
    }

    fn card(&self, id: &str) -> Card {
        self.wait(|event| match event {
            Event::Card { card, .. } if card.id == id => Some(card),
            _ => None,
        })
    }

    /// Our own results for this text, once everybody has answered.
    fn found(&self, text: &str) -> Vec<Item> {
        let search = self.engine.search(text);
        self.wait(|event| match event {
            Event::Results { search: s, items, whole: true } if s == search => Some(ours(items)),
            _ => None,
        })
    }
}

fn ours(items: Vec<Item>) -> Vec<Item> {
    items.into_iter().filter(|i| i.provider == ID).collect()
}

/// An event `days` from today at this hour, an hour long.
fn at(title: &str, days: i64, hour: i64, more: &str) -> String {
    let day = ZonedDateTime::now().date().checked_add(jiff::Span::new().days(days)).unwrap();
    let day = day.strftime("%Y%m%d");
    format!("BEGIN:VEVENT\nUID:{title}\nSUMMARY:{title}\nDTSTART:{day}T{hour:02}0000\nDTEND:{day}T{hour:02}4500\n{more}\nEND:VEVENT\n")
}

fn lines(entry: &Entry) -> Vec<String> {
    entry.text().lines().map(str::to_string).collect()
}

/// Everything that is shown or kept of an entry, whatever it is.
fn all(entry: &impl std::fmt::Debug) -> String {
    format!("{entry:?}")
}

#[test]
fn nothing_is_there_yet() {
    let t = Test::new("empty");
    let entry = t.run("agenda");
    assert!(entry.text().contains("There is no calendar yet"), "{entry:?}");
    assert!(t.found("standup").is_empty());
    t.engine.opened();
    // Nobody wrote anything, not even a folder.
    assert!(!t.folder.0.join("state").exists());
    let Phase::Failed(why) = t.run("agenda blah").state else { panic!() };
    assert!(why.contains("Which day"), "{why}");
}

#[test]
fn lists_what_is_due_in_all_parts() {
    let t = Test::new("list");
    let inside =
        [at("Dentist", 1, 10, "LOCATION:Main street 1"), at("Early", 1, 8, ""), at("Far away", 20, 10, ""), at("Next week", 6, 23, "")];
    let file = t.folder.file("my things.ics", &calendar(&inside.concat()));
    let entry = t.run(&format!("agenda add {}", file.display()));
    assert_eq!(entry.text(), "Added my things with 4 events. “agenda remove 1” takes it away");
    let now = ZonedDateTime::now();
    let tomorrow = now.date().tomorrow().unwrap();
    let day =
        |date: jiff::civil::Date, hour| date.at(hour, 0, 0, 0).to_zoned_datetime(TimeZone::system()).unwrap().timestamp().as_millisecond();
    let due = |kind, title: &str, from, whole_day| Due {
        id: title.into(),
        title: title.into(),
        kind,
        from,
        to: None,
        whole_day,
        note: String::new(),
        source: String::new(),
        provider: String::new(),
        action: Some(Action::Activate(json!({}))),
    };
    let week_ago = now.date().checked_sub(jiff::Span::new().days(7)).unwrap();
    *lock(&t.other.0) = vec![
        due(DueKind::Reminder, "Tea", day(tomorrow, 9), false),
        due(DueKind::Todo, "Taxes", day(week_ago, 0), true),
        due(DueKind::Todo, "Cake", day(tomorrow, 0), true),
        // As a plugin says it: without an end, and without something that Enter could start.
        Due { source: "Matches".into(), note: "Away".into(), action: None, ..due(DueKind::Event, "Football", day(tomorrow, 11), false) },
    ];
    let entry = t.run("agenda 2");
    let expected = [
        show::heading(now.date(), now.date()),
        "Overdue  Taxes".into(),
        show::heading(tomorrow, now.date()),
        "08:00–08:45  Early".into(),
        "09:00  Tea".into(),
        "10:00–10:45  Dentist".into(),
        "11:00  Football".into(),
        "Any time  Cake".into(),
    ];
    assert_eq!(lines(&entry), expected);
    let Block::List(rows) = &entry.blocks[3] else { panic!("{entry:?}") };
    let about: Vec<_> = rows.iter().map(|r| (r.subtitle.as_str(), r.provider.as_str())).collect();
    assert_eq!(
        about,
        [("", "agenda"), ("Reminder", "other"), ("Main street 1", "agenda"), ("Matches · Away", "agenda"), ("Todo", "other")]
    );
    // Enter goes to the one who has it.
    t.engine.activate(&rows[1], 0, Activation::default());
    while t.other.1.load(Ordering::Relaxed) == 0 {
        std::thread::sleep(Duration::from_millis(1));
    }
    t.engine.activate(&rows[2], 0, Activation { press: 7, ..Activation::default() });
    let page = t.page();
    assert_eq!((page.title.as_str(), page.press), ("Dentist", 7));
    assert!(all(&page.cards).contains("Main street 1"));
    t.engine.activate(&rows[3], 0, Activation::default());
    let page = t.page();
    assert_eq!((page.title.as_str(), page.cards.len()), ("Football", 1));
    assert!(all(&page.cards).contains("Tomorrow 11:00") && all(&page.cards).contains("Matches"));
    // Other days.
    assert_eq!(t.run("agenda tomorrow").blocks.len(), 2);
    assert!(t.run("agenda 7").text().contains("23:00–23:45  Next week"));
    assert!(t.run("agenda 31").text().contains("Far away"));
    let month = t.run(&format!("cal {}", tomorrow.strftime("%Y-%m")));
    let Block::Output(grid) = &month.blocks[0] else { panic!("{month:?}") };
    assert!(grid[0].text().contains(&tomorrow.strftime("%B %Y").to_string()));
    assert!(grid.iter().any(|l| l.text().contains(&format!("{}•", tomorrow.day()))), "{grid:?}");
    // It can't be added twice, and it goes away again.
    assert!(matches!(t.run(&format!("agenda add {}", file.display())).state, Phase::Failed(_)));
    assert!(t.run("agenda calendars").text().contains("1  my things"));
    assert!(matches!(t.run("agenda remove 2").state, Phase::Failed(_)));
    assert!(t.run("agenda remove my things").text().contains("isn't in the agenda any more"));
    assert!(file.exists() && t.run("agenda").text().contains("Taxes"));
}

#[test]
fn folders_as_vdirsyncer_writes_them() {
    let t = Test::new("folder");
    for n in 0..300 {
        t.folder.file(&format!("dav/work/{n}.ics"), &calendar(&at(&format!("Work {n}"), n / 100, n % 24, "")));
    }
    t.folder.file("dav/work/displayname", "At work\n");
    t.folder.file("dav/home/a.ics", &calendar(&at("Cinema", 1, 20, "")));
    t.folder.file("dav/home/notes.txt", "BEGIN:VCALENDAR");
    t.folder.file("dav/.hidden/a.ics", &calendar(&at("Hidden", 1, 20, "")));
    let folder = t.folder.0.join("dav");
    let entry = t.run(&format!("agenda add {}", folder.display()));
    assert!(entry.text().contains("home, At work with 301 events"), "{}", entry.text());
    let first = t.agenda.0.shelf();
    // One changes, one goes, one comes: the others are not read again.
    let changed = t.folder.file("dav/home/a.ics", &calendar(&at("Theatre with friends", 1, 20, "")));
    std::fs::remove_file(folder.join("work/7.ics")).unwrap();
    t.folder.file("dav/home/b.ics", &calendar(&at("Dinner", 1, 18, "")));
    let second = t.agenda.0.shelf();
    let count = |s: &Shelf| s.calendars.iter().map(|c| c.events()).sum::<usize>();
    assert_eq!((count(&first), count(&second)), (301, 301));
    let same = second.calendars[1].files.iter().filter(|f| first.calendars[1].files.iter().any(|o| Arc::ptr_eq(o, f))).count();
    assert_eq!(same, 299);
    assert!(second.calendars[0].files.iter().any(|f| f.path == changed && &*f.events[0].title == "Theatre with friends"));
    // Several calendars, so each event says whose it is.
    assert!(all(&t.run("agenda tomorrow")).contains("At work"));
    // A pipe would wait for ever, a link could lead anywhere, and a file without rights is told about.
    let pipe = std::process::Command::new("mkfifo").arg(folder.join("home/pipe.ics")).status();
    assert!(pipe.is_ok_and(|s| s.success()));
    std::os::unix::fs::symlink("/dev/zero", folder.join("home/zero.ics")).unwrap();
    let closed = t.folder.file("dav/home/closed.ics", "x");
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o0)).unwrap();
    let shelf = t.agenda.0.shelf();
    assert_eq!((count(&shelf), shelf.calendars[0].problems.len()), (301, 1), "{:?}", shelf.calendars[0].problems);
    let entry = t.run("agenda add /dev/zero");
    assert!(matches!(entry.state, Phase::Failed(_)), "{entry:?}");
}

#[test]
fn the_search_knows_what_comes_next() {
    let t = Test::new("search");
    let inside = [at("Yoga class", 3, 10, "RRULE:FREQ=DAILY"), at("Yoghurt tasting", 1, 9, ""), at("Holiday", 40, 9, "")];
    let file = t.folder.file("a.ics", &calendar(&inside.concat()));
    t.run(&format!("agenda add {}", file.display()));
    t.engine.opened();
    let search = t.engine.search("yog");
    // The list is made while the prompt already answers, and then it comes by itself.
    let items = t.wait(|event| match event {
        Event::Results { search: s, items, .. } if s == search => Some(ours(items)).filter(|i| !i.is_empty()),
        _ => None,
    });
    let titles: Vec<_> = items.iter().map(|i| i.title.as_str()).collect();
    assert_eq!(titles, ["Yoghurt tasting", "Yoga class"]);
    assert!(items[0].subtitle.starts_with("Tomorrow 09:00–09:45"), "{}", items[0].subtitle);
    t.engine.activate(&items[1], 0, Activation::default());
    assert_eq!(t.page().title, "Yoga class");
    for nothing in ["yo", "holiday", "agenda yoga", "cal yoga"] {
        assert!(t.found(nothing).is_empty(), "{nothing}");
    }
    // With the window closed only the short list stays.
    t.engine.closed();
    while lock(&t.agenda.0.shelf).is_some() {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(lock(&t.agenda.0.state).soon.is_some());
}

#[test]
fn a_crash_doesnt_end_the_search_for_ever() {
    let t = Test::new("crash");
    lock(&t.agenda.0.state).looking = true;
    let looking = soon::Looking(t.agenda.0.clone());
    let crash = std::thread::spawn(move || {
        let _looking = looking;
        panic!("a strange file");
    });
    assert!(crash.join().is_err());
    let state = lock(&t.agenda.0.state);
    assert!(!state.looking && state.soon.is_some());
}

#[test]
fn a_page_with_two_weeks() {
    let t = Test::new("page");
    t.engine.opened();
    let call = "DESCRIPTION:Bring cake\\nhttps://meet.example.org/abc\nLOCATION:https://zoom.us/j/123";
    let inside = [at("Meeting", 2, 10, call), at("Later", 13, 9, ""), at("Too late", 14, 9, "")];
    let file = t.folder.file("a.ics", &calendar(&inside.concat()));
    t.run(&format!("agenda add {}", file.display()));
    t.engine.submit_with("agenda page", Activation { press: 3, ..Activation::default() });
    let page = t.page();
    assert_eq!((page.press, page.columns, page.title.as_str()), (3, 2, "The next 14 days"));
    let shown = all(&page.cards);
    assert!(shown.contains("Meeting") && shown.contains("Later") && !shown.contains("Too late"), "{shown}");
    assert!(page.cards.iter().any(|c| c.column == 1 && matches!(c.body, Body::Grid(_))));
    let day = &page.cards[0];
    let Body::List { rows, .. } = &day.body else { panic!("{day:?}") };
    t.engine.page_event(&page, PageEvent::Row { card: day.id.clone(), row: rows[0].id.clone(), button: None });
    let about = t.card("about");
    assert_eq!(about.title, "Meeting");
    assert!(all(&about).contains("Bring cake"));
    let links = t.card("links");
    let Body::List { rows, .. } = &links.body else { panic!("{links:?}") };
    let titles: Vec<_> = rows.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(titles, ["Join the call at zoom.us", "Open meet.example.org"]);
    // Nothing is opened before Enter, and then this one.
    let enter = PageEvent::Row { card: "links".into(), row: rows[1].id.clone(), button: None };
    t.engine.page_event_with(&page, enter, Activation { token: Some("t".into()), ..Activation::default() });
    let (url, token) = t.wait(|event| if let Event::Open { url, activation } = event { Some((url, activation.token)) } else { None });
    assert_eq!((url.as_str(), token.as_deref()), ("https://meet.example.org/abc", Some("t")));
    // Rows that aren't there are nothing.
    for (card, row) in [("links", "9"), ("links", "x"), ("2020-01-01", "x"), ("", "")] {
        t.engine.page_event(&page, PageEvent::Row { card: card.into(), row: row.into(), button: None });
    }
    // Another event comes: the page shows it, and what was chosen stays.
    std::fs::write(&file, calendar(&[at("Meeting", 2, 10, call), at("New one", 1, 9, "")].concat())).unwrap();
    t.agenda.0.changed();
    let page = t.page();
    let shown = all(&page.cards);
    assert!(shown.contains("New one") && shown.contains("Bring cake") && page.press == 0, "{shown}");
    t.engine.page_event(&page, PageEvent::Closed);
    while lock(&t.agenda.0.state).page.is_some() {
        std::thread::sleep(Duration::from_millis(1));
    }
}

// ---------- the web ----------

/// A web server for one calendar: it answers with what `reply` says, and tells what it was asked.
fn server(reply: impl Fn(&str) -> String + Send + 'static) -> (SocketAddr, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let web = listener.local_addr().unwrap();
    let (asked, questions) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut head = String::new();
            let mut input = BufReader::new(stream.try_clone().unwrap());
            while input.read_line(&mut head).is_ok_and(|n| n > 2) {}
            let answer = reply(&head);
            let _ = asked.send(head);
            let _ = stream.write_all(answer.as_bytes());
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let _ = stream.read(&mut [0; 16]);
        }
    });
    (web, questions)
}

fn answer(status: &str, headers: &str, body: &str) -> String {
    format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

const ADDRESS: &str = "https://calendar.example/private-SECRETKEY/basic.ics?token=SECRETTOO";

/// No file of ours but sources.json, and nothing that is shown or kept, may have the address in it.
fn no_secret(t: &Test, in_file: bool) {
    while let Ok(event) = t.events.try_recv() {
        assert!(!all(&event).contains("SECRET"), "{event:?}");
    }
    assert!(!all(&t.store.load(None, 1000)).contains("SECRET"));
    assert!(!all(&t.engine.log(None, 1000)).contains("SECRET"));
    assert!(!all(&t.engine.history(1000)).contains("SECRET"));
    no_secret_files(t, in_file);
}

fn no_secret_files(t: &Test, in_file: bool) {
    // Without a calendar there isn't even a folder.
    for file in std::fs::read_dir(t.folder.0.join("state")).into_iter().flatten().flatten() {
        let has = std::fs::read_to_string(file.path()).unwrap().contains("SECRET");
        assert_eq!(has, in_file && file.file_name() == "sources.json", "{:?}", file.path());
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600, "{:?}", file.path());
    }
}

#[test]
fn a_calendar_from_the_web() {
    let body = Arc::new(Mutex::new(calendar(&at("From the web", 1, 10, ""))));
    let served = body.clone();
    let (web, asked) = server(move |head| match head.to_ascii_lowercase().contains("if-none-match: \"v1\"") {
        true => answer("304 Not Modified", "", ""),
        false => answer("200 OK", "ETag: \"v1\"\r\n", &lock(&served)),
    });
    let secrets = Arc::new(InMemory::default());
    let t = Test::with("web", secrets.clone(), Http::with_server(web), "");
    let entry = t.run(&format!("agenda add {}", ADDRESS.replace("https:", "webcal:")));
    assert_eq!(entry.input, "agenda add calendar.example");
    assert!(entry.text().starts_with("Added calendar.example with 1 event."), "{}", entry.text());
    assert!(asked.recv().unwrap().starts_with("GET /private-SECRETKEY/basic.ics?token=SECRETTOO "));
    assert_eq!(secrets.get(sources::OWNER, "c1").unwrap().unwrap().reveal(), ADDRESS);
    // Within the hour nobody asks again.
    assert!(t.run("agenda 2").text().contains("From the web"));
    t.show();
    assert!(asked.try_recv().is_err());
    // After it, only whether there is something new.
    let copy = |change: fn(&mut Copy)| {
        let mut state = lock(&t.agenda.0.state);
        change(state.copies.get_mut("c1").unwrap());
        let copy = state.copies["c1"].clone();
        drop(state);
        std::fs::write(t.folder.0.join("state/c1.json"), serde_json::to_vec(&copy).unwrap()).unwrap();
    };
    copy(|c| c.next -= HOUR);
    assert!(t.run("agenda 2").text().contains("From the web"));
    assert!(asked.recv().unwrap().contains("\"v1\""));
    let fresh = lock(&t.agenda.0.state).copies["c1"].clone();
    assert!(!fresh.old(now_ms()) && fresh.problem.is_empty());
    assert!(asked.try_recv().is_err());
    no_secret(&t, false);
    // Not into the backup either, but it says so.
    let backup = Folder::new("backup");
    assert!(t.agenda.save(&backup.0).unwrap().unwrap().contains("1 calendar"));
    assert_eq!(std::fs::read_dir(&backup.0).unwrap().count(), 0);
    // It goes with everything that belongs to it.
    t.run("agenda remove calendar.example");
    assert!(secrets.names(sources::OWNER).unwrap().is_empty() && !t.folder.0.join("state/c1.ics").exists());
}

#[test]
fn a_server_with_problems() {
    let reply = Arc::new(Mutex::new(answer("200 OK", "", &calendar(&at("Old news", 1, 10, "")))));
    let served = reply.clone();
    let (web, _asked) = server(move |_| lock(&served).clone());
    let t = Test::with("problems", Arc::new(NoSecrets), Http::with_server(web), "");
    // The user reads that there is no keyring, before anything is saved.
    let ask = || {
        let entry = t.run(&format!("agenda add {ADDRESS}"));
        assert!(entry.text().contains("There is no keyring here, so nothing is saved yet"), "{}", entry.text());
        assert!(t.agenda.0.sources.all().0.is_empty() && !t.folder.0.join("state").exists());
        let Some(Block::List(rows)) = entry.blocks.last() else { panic!("{entry:?}") };
        rows[0].clone()
    };
    let gone = |row: &Item| {
        t.engine.activate(row, 0, Activation::default());
        assert!(all(&t.ended().state).contains("isn't here any more"));
    };
    // The address isn't kept for longer than the window is open, and a row counts once and only for its own address.
    let first = ask();
    t.agenda.closed();
    gone(&first);
    let second = ask();
    gone(&first);
    assert!(!t.folder.0.join("state").exists());
    t.engine.activate(&second, 0, Activation::default());
    let entry = t.ended();
    assert!(entry.text().starts_with("Added calendar.example with 1 event.") && entry.text().contains("Only you can read"), "{entry:?}");
    assert!(t.run("agenda calendars").text().contains("its address is in a file"));
    no_secret(&t, true);
    gone(&second);
    assert_eq!(t.agenda.0.sources.all().0.len(), 1);
    let whole = calendar(&at("New", 1, 10, ""));
    for (new, said) in [
        (answer("404 Not Found", "", "SECRET"), "calendar.example has no calendar at this address any more"),
        (answer("403 Forbidden", "", ""), "calendar.example doesn't give this calendar away"),
        (answer("500 Oh no", "", ""), "calendar.example has a problem (500)"),
        (answer("200 OK", "", "<html>Please log in</html>"), "calendar.example sent something that isn't a calendar"),
        (answer("200 OK", "", &whole[..whole.len() - 20]), "calendar.example sent only a part of the calendar"),
        (answer("302 Found", "Location: https://evil.example/SECRET\r\n", ""), "evil.example"),
        (answer("302 Found", "Location: http://calendar.example/SECRET\r\n", ""), "alendar.example"),
        (answer("304 Not Modified", "", ""), ""),
        ("nonsense".into(), "calendar.example"),
        (String::new(), "calendar.example"),
    ] {
        *lock(&reply) = new.clone();
        let entry = t.run("agenda update");
        assert!(entry.text().contains("Old news"), "{new}: {}", entry.text());
        assert!(entry.text().contains(said), "{new}: {}", entry.text());
        assert_eq!(entry.text().contains("What is here is from just now"), !said.is_empty(), "{new}: {}", entry.text());
        no_secret(&t, true);
    }
    // Repaired.
    *lock(&reply) = answer("200 OK", "", &whole);
    let entry = t.run("agenda update");
    assert!(entry.text().contains("New") && !entry.text().contains("Old news") && !entry.text().contains("example"), "{}", entry.text());
}

/// Nanoseconds that all threads of this process have worked.
fn worked() -> u64 {
    let threads = std::fs::read_dir("/proc/self/task").unwrap().flatten();
    let of = |t: std::fs::DirEntry| std::fs::read_to_string(t.path().join("schedstat")).ok()?.split(' ').next()?.parse::<u64>().ok();
    threads.filter_map(of).sum()
}

/// With one calendar from the web, after its page was open: alone, with --ignored --nocapture.
#[test]
#[ignore = "takes ten seconds and only prints a number"]
fn what_it_costs_while_hidden() {
    let (web, asked) = server(|_| answer("200 OK", "", &calendar(&at("Soon", 0, 23, "RRULE:FREQ=HOURLY"))));
    let t = Test::with("hidden", Arc::new(InMemory::default()), Http::with_server(web), "");
    t.run(&format!("agenda add {ADDRESS}"));
    asked.recv().unwrap();
    t.engine.opened();
    t.show();
    t.engine.closed();
    std::thread::sleep(Duration::from_secs(2));
    let before = worked();
    std::thread::sleep(Duration::from_secs(10));
    println!("{:.3} ms in 10 s, with this test itself", (worked() - before) as f64 / 1e6);
    assert!(asked.try_recv().is_err() && lock(&t.agenda.0.shelf).is_none());
}

/// A keyring that is locked, and a user who opens it when asked, or doesn't.
#[derive(Default)]
struct Locked {
    all: InMemory,
    locked: AtomicBool,
    yes: AtomicBool,
    asked: AtomicUsize,
    /// What is in another part of the keyring, which is still locked.
    unseen: Mutex<BTreeSet<String>>,
    /// It asks before it removes something, also when it is open.
    confirms: AtomicBool,
}

const UNSEEN: &str = "there is nothing in what is open of the keyring, and another part of it is still locked. It may be in there";

impl Locked {
    fn open(&self) -> Result<(), String> {
        if self.locked.load(Ordering::Relaxed) {
            self.ask()?;
            self.locked.store(false, Ordering::Relaxed);
        }
        Ok(())
    }
    fn ask(&self) -> Result<(), String> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        // As long as a user takes to read the question.
        std::thread::sleep(Duration::from_millis(600));
        let yes = self.yes.load(Ordering::Relaxed);
        yes.then_some(()).ok_or("the keyring asked you, and the answer was no".into())
    }
}

impl Secrets for Locked {
    fn get(&self, owner: &str, name: &str) -> Result<Option<launcher_core::Secret>, String> {
        if lock(&self.unseen).contains(name) {
            return Err(UNSEEN.into());
        }
        self.open().and_then(|_| self.all.get(owner, name))
    }
    fn set(&self, owner: &str, name: &str, secret: &launcher_core::Secret) -> Result<(), String> {
        self.open().and_then(|_| self.all.set(owner, name, secret))
    }
    fn remove(&self, owner: &str, name: &str) -> Result<(), String> {
        if lock(&self.unseen).contains(name) {
            return Err(UNSEEN.into());
        }
        if self.confirms.load(Ordering::Relaxed) {
            self.ask()?;
        }
        self.open().and_then(|_| self.all.remove(owner, name))
    }
    fn names(&self, owner: &str) -> Result<Vec<String>, String> {
        let (mut names, unseen) = (self.all.names(owner)?, lock(&self.unseen));
        names.retain(|n| !unseen.contains(n));
        if names.is_empty() && !unseen.is_empty() { Err(UNSEEN.into()) } else { Ok(names) }
    }
    fn confirms(&self) -> bool {
        self.confirms.load(Ordering::Relaxed)
    }
    fn locked(&self, owner: &str) -> Result<bool, String> {
        Ok(self.locked.load(Ordering::Relaxed) || self.names(owner).is_err())
    }
}

/// The same calendars 25 hours later, after a new start.
fn next_day(t: Test, secrets: &Arc<Locked>, http: Http) -> Test {
    let mut copy = Copy::read(&t.folder.0.join("state"), "c1");
    copy.next -= 25 * HOUR;
    copy.fresh -= 25 * HOUR;
    std::fs::write(t.folder.0.join("state/c1.json"), serde_json::to_vec(&copy).unwrap()).unwrap();
    let again = Agenda::with(t.folder.0.join("state"), secrets.clone(), http);
    Test::start(t.folder, again)
}

/// KeePassXC with two databases, and only one of them is open.
#[test]
fn a_part_of_the_keyring_is_locked() {
    let (web, asked) = server(|_| answer("200 OK", "", &calendar(&at("Two parts", 1, 10, ""))));
    let secrets = Arc::new(Locked::default());
    let t = Test::with("parts", secrets.clone(), Http::with_server(web), "");
    t.run(&format!("agenda add {ADDRESS}"));
    asked.recv().unwrap();
    lock(&secrets.unseen).insert("c1".into());
    let t = next_day(t, &secrets, Http::with_server(web));
    // The calendar is there, and why it is old, in the words of the keyring.
    let text = t.run("agenda update").text();
    assert!(text.contains("Two parts") && text.contains("It may be in there") && !text.contains("no calendar yet"), "{text}");
    assert!(all(&t.show().cards).contains("It may be in there"));
    assert!(asked.try_recv().is_err());
    // It can't say what it has, but it takes a new one.
    let entry = t.run(&format!("agenda add {ADDRESS}2"));
    assert!(entry.text().starts_with("Added calendar.example with 1 event."), "{}", entry.text());
    assert!(asked.recv().unwrap().contains("SECRETTOO2 "));
    // Now one of the two can be read.
    let text = t.run("agenda update").text();
    assert!(text.contains("isn't in what is open of the keyring"), "{text}");
    assert!(asked.recv().unwrap().contains("SECRETTOO2 ") && asked.try_recv().is_err());
    // What can't be taken out of the keyring stays in the list too.
    let Phase::Failed(why) = t.run("agenda remove 1").state else { panic!() };
    assert!(why.contains("It may be in there") && t.agenda.0.sources.all().0.len() == 2, "{why}");
    no_secret(&t, false);
    // All of it is open again.
    lock(&secrets.unseen).clear();
    let text = t.run("agenda update").text();
    assert!(!text.contains("keyring") && !text.contains("ago"), "{text}");
    assert_eq!(asked.iter().take(2).filter(|a| a.contains("SECRETTOO2 ")).count(), 1);
}

#[test]
fn a_locked_keyring_is_opened_only_by_the_user() {
    let (web, asked) = server(|_| answer("200 OK", "", &calendar(&at("Behind a lock", 1, 10, ""))));
    let secrets = Arc::new(Locked::default());
    let t = Test::with("locked", secrets.clone(), Http::with_server(web), "");
    t.run(&format!("agenda add {ADDRESS}"));
    asked.recv().unwrap();
    secrets.locked.store(true, Ordering::Relaxed);
    let t = next_day(t, &secrets, Http::with_server(web));
    let entry = t.run("agenda 2");
    assert!(entry.text().contains("Behind a lock") && entry.text().contains("is locked"), "{}", entry.text());
    assert!(entry.text().contains("25 hours ago"), "{}", entry.text());
    // A plugin gets the same, and no question.
    t.engine.submit_from("agenda update", launcher_core::Source::Plugin { id: "x".into(), why: String::new() });
    assert!(t.ended().text().contains("25 hours ago"));
    let page = t.show();
    assert_eq!(page.buttons.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(), ["unlock"]);
    assert_eq!((secrets.asked.load(Ordering::Relaxed), asked.try_recv().is_err()), (0, true));
    // The user says no: nothing changes, and an address that comes now isn't written into a file instead.
    assert!(matches!(t.run("agenda remove 1").state, Phase::Failed(_)));
    assert!(matches!(t.run(&format!("agenda add {ADDRESS}2")).state, Phase::Failed(_)));
    assert_eq!((t.agenda.0.sources.all().0.len(), secrets.asked.load(Ordering::Relaxed)), (1, 2));
    no_secret(&t, false);
    // With the window open, it steps aside, and the page stays closed.
    t.engine.opened();
    t.engine.page_event(&page, PageEvent::Button("unlock".into()));
    t.wait(|event| matches!(event, Event::Hide).then(|| t.engine.closed()));
    let text = t.wait(|event| if let Event::Notify { text, .. } = event { Some(text) } else { None });
    assert!(text.contains("nothing has changed") && asked.try_recv().is_err());
    // This time yes: the page comes back with what is new, and the press of the window.
    secrets.yes.store(true, Ordering::Relaxed);
    t.engine.opened();
    t.engine.page_event(&page, PageEvent::Button("unlock".into()));
    t.wait(|event| matches!(event, Event::Hide).then(|| t.engine.closed()));
    t.wait(|event| if let Event::Reveal(shown) = event { shown.send(9).ok() } else { None });
    let page = t.wait(|event| if let Event::Page(page) = event { Some(page).filter(|p| p.press == 9) } else { None });
    assert!(page.buttons.is_empty() && all(&page.cards).contains("Behind a lock"));
    asked.recv().unwrap();
}

/// KeePassXC asks before it removes something, and the window is in the way of that question.
#[test]
fn a_calendar_stays_when_the_keyring_keeps_its_address() {
    let (web, asked) = server(|_| answer("200 OK", "", &calendar(&at("Kept", 1, 10, ""))));
    let secrets = Arc::new(Locked::default());
    let t = Test::with("confirms", secrets.clone(), Http::with_server(web), "");
    t.run(&format!("agenda add {ADDRESS}"));
    asked.recv().unwrap();
    secrets.confirms.store(true, Ordering::Relaxed);
    let steps_aside = || {
        t.engine.opened();
        t.engine.submit("agenda remove 1").unwrap();
        t.wait(|event| matches!(event, Event::Hide).then(|| t.engine.closed()));
    };
    steps_aside();
    let text = t.wait(|event| if let Event::Notify { text, .. } = event { Some(text) } else { None });
    assert!(text.contains("nothing has changed") && matches!(t.ended().state, Phase::Failed(_)));
    assert!(t.run("agenda 2").text().contains("Kept"));
    assert_eq!((t.agenda.0.sources.all().0.len(), secrets.names(sources::OWNER).unwrap().len()), (1, 1));
    secrets.yes.store(true, Ordering::Relaxed);
    steps_aside();
    t.wait(|event| if let Event::Reveal(shown) = event { shown.send(9).ok() } else { None });
    assert!(t.ended().text().contains("Its copy here is deleted"));
    assert!(t.agenda.0.sources.all().0.is_empty() && secrets.names(sources::OWNER).unwrap().is_empty());
}

#[test]
fn addresses_in_the_settings() {
    let (web, asked) = server(|_| answer("200 OK", "", &calendar(&at("Set", 1, 10, ""))));
    let list = format!("[calendar]\nsources = ['{ADDRESS}', '/nowhere/at/all']");
    let t = Test::with("settings", Arc::new(NoSecrets), Http::with_server(web), &list);
    let entry = t.run("agenda 2");
    asked.recv().unwrap();
    let text = entry.text();
    assert!(text.contains("Set"), "{text}");
    assert!(text.contains("/nowhere/at/all: there is no such file or folder"), "{text}");
    assert!(t.run("agenda calendars").text().contains("1  calendar.example"));
    // The address must not get into one more file, so the list isn't ours to change.
    let file = t.folder.file("a.ics", &calendar(&at("x", 1, 10, "")));
    for line in ["agenda remove 1".into(), "agenda remove 2".into(), format!("agenda add {}", file.display())] {
        assert!(all(&t.run(&line).state).contains("Change “sources” under [calendar]"), "{line}");
    }
    assert!(!t.folder.0.join("chosen/chosen.json").exists());
    no_secret(&t, false);
    // Taken out of the settings, its copy goes too.
    assert_eq!(std::fs::read_dir(t.folder.0.join("state")).unwrap().count(), 2);
    t.folder.file("config/config.toml", "[calendar]\ndays = 5");
    t.run("config reload");
    assert!(t.run("agenda").text().contains("There is no calendar yet"));
    assert_eq!(std::fs::read_dir(t.folder.0.join("state")).unwrap().count(), 0);
}

#[test]
fn whatever_may_be_an_address_stays_off_the_disk() {
    let (web, _asked) = server(|_| answer("404 Not Found", "", ""));
    let t = Test::with("private", Arc::new(NoSecrets), Http::with_server(web), "");
    for line in [
        format!("agenda add {ADDRESS}"),
        format!("agenda add \"{ADDRESS}\""),
        format!("agenda {ADDRESS}"),
        format!("agenda ad {ADDRESS}"),
        format!("agenda remove {ADDRESS}"),
        format!("cal {ADDRESS}"),
        "agenda add calendar.example/SECRET".into(),
        "agenda add webcal:SECRET".into(),
        "agenda add http://calendar.example/SECRET".into(),
        "agenda add https://10.0.0.1/SECRET".into(),
        "agenda add ftp://calendar.example/SECRET".into(),
        "agenda add ~/Calendars https://calendar.example/SECRET".into(),
        "agenda add /nowhere https://calendar.example/SECRET".into(),
        "agenda calendar.example/SECRET".into(),
        "agenda calendar.example/verylongpathwithout/any/colon/SECRET".into(),
    ] {
        assert!(t.agenda.private(&line), "{line}");
        let shown = t.run(&line);
        // The line itself stands there until the window closes, but nothing else says it again.
        assert!(!all(&shown.state).contains("SECRET") && !all(&shown.blocks).contains("SECRET"), "{shown:?}");
        assert!(!all(&t.store.load(None, 100)).contains("SECRET"), "{line}");
        assert!(t.engine.history(100).is_empty(), "{line}");
    }
    for line in
        ["agenda", "agenda 7", "agenda next week", "agenda add ~/Calendars", "agenda add /a/b c.ics", "agenda add file:///a", "cal 2027-12"]
    {
        assert!(!t.agenda.private(line), "{line}");
    }
}

/// An alias hides the word, but not from the engine.
#[test]
fn an_address_behind_an_alias_is_as_private() {
    let (web, asked) = server(|_| answer("200 OK", "", &calendar(&at("Behind an alias", 1, 10, ""))));
    let aliases = "[aliases]\nga = 'agenda add'\nmore = 'ga'\nshow = 'agenda'";
    let t = Test::with("alias", Arc::new(InMemory::default()), Http::with_server(web), aliases);
    for (n, line) in ["ga ", "more ", "show add ", "agenda 2 && ga "].iter().enumerate() {
        let line = format!("{line}{ADDRESS}{n}");
        t.engine.submit(&line).unwrap();
        // The line itself ends too, with nothing in it.
        t.wait(|event| {
            matches!(event, Event::Entry(e) if e.input == "agenda add calendar.example" && e.state == Phase::Done).then_some(())
        });
        asked.recv().unwrap();
        assert!(!t.engine.keeps(&line), "{line}");
        assert!(!all(&t.store.load(None, 1000)).contains("SECRET") && !all(&t.engine.history(1000)).contains("SECRET"), "{line}");
        no_secret_files(&t, false);
    }
    assert_eq!(t.agenda.0.sources.all().0.len(), 4);
    for line in ["alias work = agenda add ", "alias work agenda add ", "alias c = cal ", "alias agenda2=agenda add "] {
        assert!(t.agenda.private(&format!("{line}{ADDRESS}")), "{line}");
    }
    assert!(!t.agenda.private("alias a = agenda 7") && !t.agenda.private("alias s = web https://example.org/?q="));
}

/// What a plugin or a timer may not do.
#[test]
fn only_the_user_chooses_calendars() {
    let t = Test::new("plugin");
    let file = t.folder.file("a.ics", &calendar(&at("Mine", 1, 10, "")));
    t.run(&format!("agenda add {}", file.display()));
    let plugin = || launcher_core::Source::Plugin { id: "x".into(), why: String::new() };
    for source in [plugin(), launcher_core::Source::Timer] {
        for line in [format!("agenda add {ADDRESS}"), "agenda add /tmp".into(), "agenda remove 1".into()] {
            t.engine.submit_from(&line, source.clone());
            let end = t.ended();
            assert!(matches!(&end.state, Phase::Failed(why) if why.contains("Only you can")), "{line}: {end:?}");
        }
    }
    assert!(t.run("agenda 2").text().contains("Mine"));
}

/// A list that can't be read is never written over.
#[test]
fn a_broken_list_stays() {
    let t = Test::new("broken");
    let list = t.folder.file("state/sources.json", "[{\"id\": \"c1\", ");
    assert!(matches!(t.run(&format!("agenda add {ADDRESS}")).state, Phase::Failed(_)));
    assert!(t.run("agenda").text().contains("can't be read"));
    assert_eq!(std::fs::read_to_string(&list).unwrap(), "[{\"id\": \"c1\", ");
    // An id that would lead out of our folder is none.
    std::fs::write(&list, "[{\"id\": \"../../x\", \"host\": \"a.example\"}, {\"id\": \"c2\", \"host\": \"b.example\"}]").unwrap();
    assert_eq!(t.agenda.0.sources.all().0.len(), 1);
}

#[test]
fn a_month_as_text() {
    let date = |t: &str| t.parse::<jiff::civil::Date>().unwrap();
    let busy = BTreeSet::from([date("2026-12-24"), date("2026-12-25"), date("2026-12-31")]);
    let text = |start| {
        show::month(date("2026-12-01"), date("2026-12-25"), &busy, start)
            .iter()
            .map(|l| l.text().trim_end().to_string())
            .collect::<Vec<_>>()
    };
    // Beside `cal -m 12 2026`.
    let expected = [
        "           December 2026", " Mo   Tu   We   Th   Fr   Sa   Su", "       1    2    3    4    5    6",
        "  7    8    9   10   11   12   13", " 14   15   16   17   18   19   20", " 21   22   23   24• [25•] 26   27",
        " 28   29   30   31•",
    ];
    assert_eq!(text(jiff::civil::Weekday::Monday), expected);
    assert_eq!(text(jiff::civil::Weekday::Sunday)[2], "            1    2    3    4    5");
    use jiff::civil::Weekday::*;
    for (locale, day) in
        [("en_US.UTF-8", Sunday), ("de_DE.UTF-8", Monday), ("ar_EG", Saturday), ("en_IN@x", Sunday), ("C.UTF-8", Monday), ("", Monday)]
    {
        assert_eq!(show::week_start(locale), day, "{locale}");
    }
}

/// Which day something is on, and what is written before it.
#[test]
fn days_of_long_events() {
    let zone = berlin();
    let due = |title: &str, from: &str, to: &str, whole_day| Due {
        id: title.into(),
        title: title.into(),
        kind: DueKind::Event,
        from: seconds(from) * 1000,
        to: Some(seconds(to) * 1000),
        whole_day,
        note: String::new(),
        source: String::new(),
        provider: String::new(),
        action: None,
    };
    let dues = [
        due("Trip", "2026-12-24T22:00:00+01:00", "2026-12-27T14:00:00+01:00", false),
        due("Holidays", "2026-12-25T00:00:00+01:00", "2026-12-27T00:00:00+01:00", true),
        due("Party", "2026-12-25T20:00:00+01:00", "2026-12-26T00:00:00+01:00", false),
        due("Over", "2026-12-25T08:00:00+01:00", "2026-12-25T09:00:00+01:00", false),
        due("On now", "2026-12-25T11:00:00+01:00", "2026-12-25T13:00:00+01:00", false),
    ];
    // Something without an end isn't on in the next month too.
    let party = Due { to: None, ..dues[2].clone() };
    let date = |t: &str| t.parse::<jiff::civil::Date>().unwrap();
    assert!(show::busy(&[party], &zone, date("2027-01-01"), date("2027-01-31")).is_empty());
    assert_eq!(show::busy(&dues, &zone, date("2026-12-01"), date("2026-12-31")).len(), 4);
    let now = "2026-12-25T12:00:00+01:00[Europe/Berlin]".parse::<ZonedDateTime>().unwrap();
    let range = words::Days { first: now.date().yesterday().unwrap(), count: 5 };
    let days = show::days(&dues, range, &now);
    let text = |day: &show::Day| {
        let rows = day.rows.iter().map(|r| format!("{}{} {}", if r.now { "*" } else { "" }, r.when, r.due.title));
        format!("{}: {}", show::heading(day.date, now.date()), rows.collect::<Vec<_>>().join(", "))
    };
    assert_eq!(
        days.iter().map(text).collect::<Vec<_>>(),
        [
            "Yesterday · Thu 24 Dec: From 22:00 Trip",
            "Today · Fri 25 Dec: *All day Trip, All day Holidays, *11:00–13:00 On now, 20:00–00:00 Party",
            "Tomorrow · Sat 26 Dec: All day Trip, All day Holidays",
            "Sun 27 Dec: Until 14:00 Trip",
        ]
    );
    let moment = |n: usize| soon::moment(&dues[n], now.timestamp().as_millisecond(), &zone);
    assert_eq!([0, 1, 2, 4].map(moment), ["Now, until Sun 27 Dec 14:00", "Today to Tomorrow", "Today 20:00–00:00", "Now, until 13:00"]);
}

/// We may stumble over a file or an event in a way that nobody has thought of. Only that one is missing then, and the user reads which.
#[test]
fn what_we_stumble_over_takes_nothing_else_away() {
    let files = Folder::new("crash-files");
    files.file("dav/a.ics", &calendar(&at("Never seen", 1, 9, "X-CRASH:1")));
    files.file("dav/b.ics", &calendar(&at("Dentist", 1, 10, "")));
    let more = files.file("more.ics", &calendar(&[at("Crash", 1, 11, ""), at("Cinema", 1, 20, "")].concat()));
    let settings = format!("[calendar]\nsources = ['{}', '{}']", files.0.join("dav").display(), more.display());
    let t = Test::with("crash", Arc::new(NoSecrets), Http::default(), &settings);
    let text = t.run("agenda tomorrow").text();
    assert!(text.contains("Dentist") && text.contains("Cinema") && !text.contains("Never seen"), "{text}");
    assert!(text.contains("dav: the file a.ics can't be read"), "{text}");
    assert!(text.contains("More has more dates than can be worked out here, so some are missing"), "{text}");
    // It isn't read again and again.
    let (first, second) = (t.agenda.0.shelf(), t.agenda.0.shelf());
    assert!(Arc::ptr_eq(&first.calendars[0].files[0], &second.calendars[0].files[0]));
    // A month says it too, because a day without a dot may have something.
    assert!(t.run("cal").text().contains("the file a.ics can't be read"));
}

/// Whoever has hundreds of events on a day doesn't push the others off the list, and what is left out is counted.
#[test]
fn a_full_day_has_something_of_everybody() {
    let files = Folder::new("full-files");
    let whole = |n: usize| {
        let day = ZonedDateTime::now().date().tomorrow().unwrap().strftime("%Y%m%d").to_string();
        format!("BEGIN:VEVENT\nUID:{n}\nSUMMARY:Number {n}\nDTSTART;VALUE=DATE:{day}\nEND:VEVENT\n")
    };
    // Both with the same name, so that it isn't the name that counts.
    let many = files.file("x/a.ics", &calendar(&(0..300).map(whole).collect::<String>()));
    let few = files.file("y/a.ics", &calendar(&[at("Dentist", 1, 10, ""), at("Cinema", 1, 20, "")].concat()));
    let settings = format!("[calendar]\nsources = ['{}', '{}']", many.display(), few.display());
    let t = Test::with("full", Arc::new(NoSecrets), Http::default(), &settings);
    *lock(&t.other.0) = vec![Due {
        id: "tea".into(),
        title: "Tea".into(),
        kind: DueKind::Reminder,
        from: now_ms() + 86_400_000,
        to: None,
        whole_day: false,
        note: String::new(),
        source: String::new(),
        provider: String::new(),
        action: None,
    }];
    let entry = t.run("agenda tomorrow");
    let text = entry.text();
    assert!(text.contains("Dentist") && text.contains("Cinema") && text.contains("Tea"), "{text}");
    assert!(lines(&entry)[0].ends_with(" · 103 more"), "{}", lines(&entry)[0]);
    let Block::List(rows) = &entry.blocks[1] else { panic!("{entry:?}") };
    assert_eq!(rows.len(), 200);
    assert!(t.show().cards[0].title.ends_with(" · 103 more"));
}

/// Enter opens what was chosen, also when a calendar has two that say they are the same. A row from an old log only knows the event.
#[test]
fn two_events_that_say_they_are_the_same() {
    let files = Folder::new("twins-files");
    let one = |title: &str| calendar(&at("m", 1, 10, "").replace("SUMMARY:m", &format!("SUMMARY:{title}")));
    files.file("dav/a.ics", &one("Not this one"));
    files.file("dav/b.ics", &one("Planning"));
    let settings = format!("[calendar]\nsources = ['{}']", files.0.join("dav").display());
    let t = Test::with("twins", Arc::new(NoSecrets), Http::default(), &settings);
    let entry = t.run("agenda tomorrow");
    let Block::List(rows) = &entry.blocks[1] else { panic!("{entry:?}") };
    let row = rows.iter().find(|r| r.title.ends_with("Planning")).unwrap();
    assert_ne!(rows[0].id, rows[1].id);
    t.engine.activate(row, 0, Activation::default());
    assert_eq!(t.page().title, "Planning");
    let Action::Activate(mut data) = row.action.clone() else { panic!("{row:?}") };
    data.as_object_mut().unwrap().retain(|name, _| ["event", "at"].contains(&name.as_str()));
    t.engine.activate(&Item { action: Action::Activate(data.clone()), ..row.clone() }, 0, Activation::default());
    assert_eq!(t.page().title, "Not this one");
    // Not that of another calendar instead.
    data["calendar"] = json!("0000000000000001");
    t.engine.activate(&Item { action: Action::Activate(data), ..row.clone() }, 0, Activation::default());
    assert_eq!(t.page().title, "Event");
}

/// The search finds what comes next in each calendar, also beside one with thousands of events.
#[test]
fn the_search_has_something_of_each_calendar() {
    let files = Folder::new("each-files");
    let many: String = (0..900).map(|n| at(&format!("Standup {n}"), 1, n % 24, "")).collect();
    let all = [files.file("a.ics", &calendar(&many)), files.file("b.ics", &calendar(&at("Yoga", 9, 10, "")))];
    let settings = format!("[calendar]\nsources = ['{}', '{}']", all[0].display(), all[1].display());
    let t = Test::with("each", Arc::new(NoSecrets), Http::default(), &settings);
    t.agenda.0.look_soon();
    while lock(&t.agenda.0.state).soon.is_none() {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(t.found("yoga").len(), 1);
}

/// What had no time is read by the next question, and what is known already takes none.
#[test]
fn what_was_too_late_comes_later() {
    let files = Folder::new("late-files");
    let many: String = (0..5000).map(|n| at(&format!("Number {n}"), 1, n % 24, "")).collect();
    let all = [files.file("a.ics", &calendar(&many)), files.file("b.ics", &calendar(&at("Dentist", 1, 10, "")))].map(Source::disk);
    let load = |reading, old| Shelf::within(Duration::from_secs(9), reading, &all, &files.0, &berlin(), old);
    let events = |shelf: &Shelf| shelf.calendars.iter().map(|c| c.events()).collect::<Vec<_>>();
    let nothing = load(Duration::ZERO, None);
    assert_eq!(events(&nothing), [0, 0]);
    for (calendar, name) in nothing.calendars.iter().zip(["a", "b"]) {
        let said = format!("{name} isn't there in full: reading it takes too long. Ask again, and more of it may be there");
        assert_eq!(calendar.problems, [said]);
    }
    // Cut in the middle of the first one: it is read again, although it hasn't changed.
    let some = load(Duration::from_millis(4), Some(&nothing));
    assert!(events(&some)[0] < 5000, "{:?}", events(&some));
    let whole = load(Duration::from_secs(9), Some(&some));
    assert_eq!((events(&whole), whole.calendars[0].problems.len()), (vec![5000, 1], 0));
    // Now nobody needs any time.
    let known = load(Duration::ZERO, Some(&whole));
    assert_eq!((events(&known), known.calendars[0].problems.len()), (vec![5000, 1], 0));
}
