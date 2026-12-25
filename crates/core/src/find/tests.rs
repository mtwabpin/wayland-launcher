use super::*;
use crate::testing::Folder;
use crate::{Activation, Database, Line, Span, State, Store, Tone, store::Memory};
use async_channel::Receiver;

const HOUR: i64 = 3_600_000;

fn entry(id: EntryId, input: &str, source: Source, blocks: Vec<Block>) -> Entry {
    Entry { id, at: id * 1000, input: input.into(), source, state: State::Done, blocks }
}
fn text(lines: &[&str]) -> Block {
    Block::Text(lines.iter().map(|l| Line::plain(l)).collect())
}
fn plugin(id: &str) -> Source {
    Source::Plugin { id: id.into(), why: "every 30 min".into() }
}
fn at(zone: &TimeZone, time: &str) -> ZonedDateTime {
    time.parse::<jiff::civil::DateTime>().unwrap().to_zoned_datetime(zone.clone()).unwrap()
}
/// Thursday, 24 December 2026.
fn read(words: &str) -> Filter {
    Filter::read(words, &at(&TimeZone::UTC, "2026-12-24T15:00:00"), |name| {
        ["Sun", "weather", "Mail Client"].into_iter().find(|n| key(n) == name).map(String::from)
    })
}

#[test]
fn a_search_or_a_path() {
    for text in [
        "/", "/parcel", " /parcel", "/parcel a/b", "/ etc/hosts", "/ tmp", "/tmp ", "/tmp file", "/tmpx", "/@links", "/github.com",
        "/a | b && c",
    ] {
        assert!(is_search(text), "{text}");
    }
    for text in ["", "a", "a /b", "/etc/hosts", "/etc/", "//", "/tmp", "/home", " /etc", "$ /parcel", "/http://a.example"] {
        assert!(!is_search(text), "{text}");
    }
}

#[test]
fn what_the_words_mean() {
    let titles = [
        ("parcel  Müller", "“parcel”, “Müller”"),
        ("@today", "Thu 24 Dec 2026"),
        ("@YESTERDAY x", "Wed 23 Dec 2026, “x”"),
        ("@thu", "Thu 24 Dec 2026"),
        ("@fri", "Fri 18 Dec 2026"),
        ("@friday", "Fri 18 Dec 2026"),
        ("@12dec", "Sat 12 Dec 2026"),
        ("@25december", "Thu 25 Dec 2025"),
        ("@29feb", "Thu 29 Feb 2024"),
        ("@2026-12-12", "Sat 12 Dec 2026"),
        // A plugin comes before a short day, and the long one is still the day.
        ("@sun", "Sun"),
        ("@sunday", "Sun 20 Dec 2026"),
        ("@plugins @Weather @mailCLIENT @commands @reminders @notifications", "plugins, weather, Mail Client, commands, timers, apps"),
        ("@links @fri @today @today rust", "Fri 18 Dec 2026, Thu 24 Dec 2026, with a link, “rust”"),
        // Nothing of this is known, so it is looked for as it stands.
        (
            "@xkcd @fr @31feb @2026-13-01 @2026-1-1 @12de @99dec @dec",
            "“@xkcd”, “@fr”, “@31feb”, “@2026-13-01”, “@2026-1-1”, “@12de”, “@99dec”, “@dec”",
        ),
        ("@", ""),
        ("", ""),
    ];
    for (words, title) in titles {
        assert_eq!(read(words).title(), title, "{words}");
    }
    assert!(read("@").is_empty() && !read("@links").is_empty() && !read("a").is_empty());
    assert_eq!(read(&"x y ".repeat(5000)).words.len(), 2);
    // Letters of several bytes at each place where a date is cut.
    for odd in ["@é2dec", "@1édec", "@12dé", "@202é-12-1", "@2026-12-é", "@1٣dec", "@\u{301}"] {
        read(odd);
    }
}

#[test]
fn days_with_a_change_of_the_clock() {
    let hours = |zone: &TimeZone, now: &str| {
        let filter = Filter::read("@today", &at(zone, now), |_| None);
        let day = filter.days[0].clone();
        assert!(filter.span() == Some((day.from, day.to)));
        let search = Search::new(&filter);
        assert!(!search.day(day.from - 1) && search.day(day.from) && search.day(day.to - 1) && !search.day(day.to));
        (
            (day.to - day.from) / HOUR,
            jiff::Timestamp::from_millisecond(day.from).unwrap().to_zoned_datetime(zone.clone()).time().to_string(),
        )
    };
    let new_york = TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").unwrap();
    assert_eq!(hours(&new_york, "2026-03-08T12:00:00"), (23, "00:00:00".into()));
    assert_eq!(hours(&new_york, "2026-11-01T01:30:00"), (25, "00:00:00".into()));
    assert_eq!(hours(&new_york, "2026-12-24T12:00:00"), (24, "00:00:00".into()));
    // Here the clock goes from 0:00 to 1:00, so the day begins at one.
    let sao_paulo = TimeZone::posix("<-03>3<-02>,M11.1.0/0,M2.3.0/0").unwrap();
    assert_eq!(hours(&sao_paulo, "2026-11-01T12:00:00"), (23, "01:00:00".into()));
    // The day before a change, seen from after it.
    let filter = Filter::read("@yesterday", &at(&new_york, "2026-11-02T00:10:00"), |_| None);
    assert_eq!((filter.days[0].to - filter.days[0].from) / HOUR, 25);
}

#[test]
fn what_fits() {
    let parts = |parts: &[&str]| Line(parts.iter().map(|t| Span { text: t.to_string(), tone: Tone::Good, bold: false }).collect());
    let mut row = item(
        "Rust 2.0".into(),
        "from a feed".into(),
        0,
        0,
        Action::Activate(serde_json::json!({ "do": [{ "open": "https://blog.example/post" }] })),
    );
    row.more = vec![("Copy".into(), Action::Copy("hidden".into()))];
    let blocks = vec![
        text(&["Your parcel comes", "MÜLLER, Straße 5"]),
        Block::Output(vec![parts(&["del", "ivery"]), Line::plain("spa"), Line::plain("ced")]),
        Block::Big("42 €".into()),
        Block::Table { head: vec!["City".into()], rows: vec![vec!["Zürich".into(), "Oslo".into()]] },
        Block::Progress { value: 0.5, label: "half done".into() },
        Block::List(vec![row]),
        Block::Image("/pictures/cafe\u{301}.png".into()),
    ];
    let e = entry(9, "track 77", plugin("weather"), blocks);
    let fits = |words: &str| read(words).fits(&e);
    for words in [
        "parcel", "PARCEL zurich 77", "müller", "muller", "mu\u{308}ller", "straße", "STRASSE", "delivery", "42", "city osl", "half",
        "rust feed", "blog.example", "@links", "@links post", "café", "cafe", "weather", "@weather", "@plugins par", "@sun @weather", "€",
    ] {
        assert!(fits(words), "{words}");
    }
    for words in ["parcels", "spaced", "comesmuller", "hidden", "@sun", "@commands", "@apps", "@timers", "parcel nothing", "@xkcd", "every"]
    {
        assert!(!fits(words), "{words}");
    }
    let mine = entry(1, "Weather oslo", Source::User, vec![text(&["see http://a.example"])]);
    assert!(
        read("@weather @links").fits(&mine) && read("@commands").fits(&mine) && !read("@plugins").fits(&mine) && !read("@sun").fits(&mine)
    );
    let mail = entry(1, "New mail", Source::App { id: "org.example.Mail".into(), name: "Mail Client".into() }, vec![]);
    assert!(read("@mailclient").fits(&mail) && read("@apps client").fits(&mail) && !read("@links").fits(&mail));
    // The launcher's own messages aren't those of a plugin.
    assert!(!read("@plugins").fits(&entry(1, "log", plugin(NAME), vec![])));
    assert!(read("").fits(&mail) && read("@timers").fits(&entry(1, "tea", Source::Timer, vec![])));
}

#[test]
fn where_the_words_are() {
    let marks = |words: &str, text: &str| read(words).marks(text).into_iter().map(|r| text[r].to_string()).collect::<Vec<_>>();
    assert_eq!(marks("müll", "Herr Müller, MU\u{308}LLER und mull"), ["Müll", "MU\u{308}LL", "mull"]);
    assert_eq!(marks("ab bc", "xabcabx"), ["abcab"]);
    assert_eq!(marks("e", "cafe\u{301}"), ["e\u{301}"]);
    assert_eq!(marks("strasse", "Große Straße"), ["Straße"]);
    assert_eq!(marks("os @links", "großer Ost"), ["oß", "Os"]);
    assert!(marks("a", "").is_empty() && marks("@links", "links").is_empty());
}

/// An engine with something in its log, and a provider that notes all it is asked.
struct Nosy(std::sync::Mutex<Vec<String>>);
impl Provider for Nosy {
    fn id(&self) -> &str {
        "nosy"
    }
    fn search(&self, query: &Query) -> Vec<Item> {
        self.0.lock().unwrap().push(query.text.clone());
        vec![]
    }
    fn commands(&self) -> Vec<CommandInfo> {
        vec![CommandInfo { name: "say".into(), usage: String::new(), about: String::new() }]
    }
    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        out.text(&call.rest);
        Ok(())
    }
}

fn start(store: Arc<dyn Store>) -> (Arc<Engine>, Receiver<Event>, Arc<Nosy>) {
    let nosy = Arc::new(Nosy(Default::default()));
    let (engine, events) = Engine::new(Default::default(), store, vec![nosy.clone(), Arc::new(Find::default())]);
    (engine, events, nosy)
}
fn run(engine: &Arc<Engine>, line: &str) -> Entry {
    let out = engine.launch(line, Source::User, Activation::default()).unwrap();
    out.0.wait(Duration::from_secs(10)).unwrap()
}
fn inputs(found: &Hits) -> Vec<&str> {
    found.entries.iter().map(|e| e.input.as_str()).collect()
}
fn found(engine: &Engine, text: &str) -> Vec<String> {
    let found = engine.find(&engine.filter(text).unwrap(), None, 99);
    assert_eq!(found.next, None);
    inputs(&found).into_iter().map(String::from).collect()
}

#[test]
fn nobody_else_hears_of_it() {
    let dir = Folder::new();
    let (engine, events, nosy) = start(Arc::new(Database::open(&dir.0).0));
    run(&engine, "say plugh");
    let results = |text: &str| {
        let number = engine.search(text);
        loop {
            if let Event::Results { search, items, whole: true } = events.recv_blocking().unwrap()
                && search == number
            {
                return items.into_iter().map(|i| i.title).collect::<Vec<_>>();
            }
        }
    };
    assert_eq!(results("/xyzzy"), Vec::<String>::new());
    assert_eq!(results("/xyzzy @y"), ["@yesterday"]);
    assert_eq!(results("/etc/xy"), ["Search the log for “etc/xy”"]);
    assert_eq!(*nosy.0.lock().unwrap(), ["/etc/xy"]);

    // When it is run all the same, the log shows only what fits, and nothing is left behind.
    while events.try_recv().is_ok() {}
    for line in ["/xyzzy", " /xyzzy @today", "/xyzzy | say a && \"b", "say 1 && /xyzzy", "/ xyz/zy"] {
        assert!(!engine.keeps(line), "{line}");
        run(&engine, line);
        let shown = loop {
            if let Event::Filter(filter) = events.recv_blocking().unwrap() {
                break filter.unwrap();
            }
        };
        assert!(shown.title().contains("“xyz"), "{line}");
    }
    assert_eq!(engine.log(None, 9).iter().map(|e| e.input.as_str()).collect::<Vec<_>>(), ["say plugh"]);
    assert!(found(&engine, "/xyzzy").is_empty() && engine.history(9) == ["say plugh"]);
    engine.end();
    for file in std::fs::read_dir(&dir.0).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        assert!(!bytes.windows(5).any(|w| w == b"xyzzy"));
    }
}

#[test]
fn private_entries_are_found_and_stay_off_the_disk() {
    let dir = Folder::new();
    let (engine, _events, _) = start(Arc::new(Database::open(&dir.0).0));
    run(&engine, "say parcel 1");
    let secret = run(&engine, " say parcel xyzzy");
    let app = Source::App { id: "org.example.Mail".into(), name: "Mail".into() };
    let mail = engine.private_entry("Your parcel", app.clone());
    mail.text("xyzzy is here");
    // Also what still runs.
    assert_eq!(found(&engine, "/xyzzy"), ["Your parcel", "say parcel xyzzy"]);
    engine.finish(&mail, Ok(()));
    run(&engine, "say parcel 2");
    assert_eq!(found(&engine, "/parcel"), ["say parcel 2", "Your parcel", "say parcel xyzzy", "say parcel 1"]);
    assert_eq!(found(&engine, "/xyzzy @mail"), ["Your parcel"]);
    assert_eq!(found(&engine, "/@commands"), ["say parcel 2", "say parcel xyzzy", "say parcel 1"]);
    // One at a time, over both.
    let (mut before, mut all) = (None, vec![]);
    loop {
        let some = engine.find(&engine.filter("/parcel").unwrap(), before, 1);
        all.extend(some.entries.into_iter().map(|e| e.id));
        before = some.next;
        if before.is_none() {
            break;
        }
    }
    assert!(all.len() == 4 && all.is_sorted_by(|a, b| a > b), "{all:?}");

    // A key isn't held, whoever pasted it into the prompt.
    run(&engine, "say otpauth://totp/parcel?secret=MADEUP");
    assert!(found(&engine, "/madeup").is_empty() && found(&engine, "/otpauth").is_empty());

    engine.remove(secret.id);
    assert_eq!(found(&engine, "/xyzzy"), ["Your parcel"]);
    engine.shared.store.flush();
    for file in std::fs::read_dir(&dir.0).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        assert!(!bytes.windows(5).any(|w| w == b"xyzzy"));
    }
    engine.clear();
    assert!(found(&engine, "/").is_empty());
}

#[test]
fn what_runs_is_searched_as_it_is_now() {
    let (engine, _events, _) = start(Arc::new(Memory::default()));
    let out = engine.entry("build", Source::User);
    let block = out.block(Block::Output(vec![Line::plain("first")]));
    out.append(block, vec![Line::plain("second")]);
    assert_eq!((found(&engine, "/second").len(), found(&engine, "/first @commands").len()), (1, 1));
    // What it has taken back isn't there any more, whatever was saved.
    out.set(block, text(&["third"]));
    assert_eq!((found(&engine, "/first").len(), found(&engine, "/third").len()), (0, 1));
    engine.remove(out.0.id);
    assert!(found(&engine, "/third").is_empty());
}

#[test]
fn only_some_of_the_log() {
    let (engine, events, _) = start(Arc::new(Memory::default()));
    engine.finish(&engine.entry("Rain at 3", plugin("weather")), Ok(()));
    engine.finish(&engine.entry("New mail", Source::App { id: "a.Mail".into(), name: "Mail Client".into() }), Ok(()));
    let filter = |line: &str| {
        run(&engine, line);
        loop {
            if let Event::Filter(filter) = events.recv_blocking().unwrap() {
                return filter.map(|f| f.title());
            }
        }
    };
    assert_eq!(filter("log only plugins"), Some("plugins".into()));
    assert_eq!(filter("log only Weather @links"), Some("weather, with a link".into()));
    assert_eq!(filter("log only mailclient say"), Some("Mail Client, say".into()));
    assert_eq!(filter("log all"), None);
    let failed = |line: &str| match run(&engine, line).state {
        State::Failed(why) => why,
        other => panic!("{line}: {other:?}"),
    };
    assert!(failed("log only wether").contains("Did you mean “weather”?"));
    assert!(
        failed("log only").contains("a word more")
            && failed("log nonsense").contains("“nonsense”")
            && failed("log all now").contains("“all”")
    );
    // All of them to choose from, and the same while typing.
    let rows = run(&engine, "log").blocks;
    let Block::List(rows) = &rows[1] else { panic!("{rows:?}") };
    let names: Vec<&str> = rows.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(names[..9], ["today", "yesterday", "commands", "plugins", "timers", "apps", "links", "weather", "mailclient"]);
    assert_eq!(rows[8].action, Action::Run("log only mailclient".into()));
    let find = Find::default();
    find.start(Arc::downgrade(&engine));
    let typed = |text: &str| find.search(&Query::new(text)).into_iter().map(|i| i.action).collect::<Vec<_>>();
    assert_eq!(typed("log only we"), ["log only weather", "log only wednesday"].map(|l| Action::Run(l.into())));
    assert_eq!(typed("log a"), [Action::Run("log all".into())]);
    assert_eq!(typed("/rain @we"), ["/rain @weather ", "/rain @wednesday "].map(|l| Action::Fill(l.into())));
    assert_eq!(typed(" /@").len(), 9);
    assert!(typed("/rain @weather").is_empty() && typed("/we").is_empty() && typed("log").is_empty() && typed("logs a").is_empty());
    assert_eq!(typed("/tmp"), [Action::Fill("/ tmp".into())]);
}

/// The quick look at what is saved never says no when the real one says yes.
#[test]
fn the_quick_look() {
    let parts =
        |parts: &[(&str, Tone)]| Line(parts.iter().map(|(t, tone)| Span { text: t.to_string(), tone: *tone, bold: false }).collect());
    let blocks = [
        Block::Output(vec![
            parts(&[("del", Tone::Good), ("iv", Tone::Normal), ("ery", Tone::Error)]),
            parts(&[("stra", Tone::Dim), ("ße", Tone::Dim)]),
        ]),
        Block::Text(vec![
            parts(&[("say \"hi\"", Tone::Normal), ("\\o/", Tone::Good)]),
            Line(vec![]),
            parts(&[("", Tone::Normal), ("x", Tone::Normal)]),
        ]),
        Block::Text(vec![parts(&[("\",\"tone\":\"", Tone::Normal), ("},{\"text\":\"", Tone::Normal), ("end", Tone::Normal)])]),
        Block::List(vec![item("Title".into(), "Sub".into(), 0, 0, Action::Copy("https://a.example/ü".into()))]),
        Block::Table { head: vec!["},{".into()], rows: vec![vec!["cell".into()]] },
    ];
    let words = [
        "delivery", "strasse", "say", "\"hi\"", "hi\"\\o/", "\\o/", "\",\"tone\":\"},{\"text\":\"end", "end", "title", "@links",
        "example/u", "cell", "},{", "track", "weather", "deliver ss end cell", "nothing", "delivery nothing", "endtitle",
    ];
    let (mut yes, mut no) = (0, 0);
    // Each block alone, and all of them together.
    for blocks in blocks.iter().map(|b| vec![b.clone()]).chain([blocks.to_vec()]) {
        let json = serde_json::to_string(&blocks).unwrap();
        for words in words {
            let filter = read(words);
            let mut search = Search::new(&filter);
            let (real, quick) = (search.text(&plugin("weather"), "track", &blocks), search.maybe(&plugin("weather"), "track", &json));
            assert!(quick || !real, "{words} in {json}");
            (yes, no) = (yes + real as usize, no + !quick as usize);
        }
    }
    assert!(yes > 30 && no > 30, "{yes} found, {no} left out at once");
}

/// What stays in memory only has a limit, the oldest go first, and a key is nowhere in it.
#[test]
fn not_all_private_entries_are_held() {
    let ids = |store: &Memory, words: &str| -> Vec<EntryId> {
        let (mut found, filter) = (Hits::default(), read(words));
        loop {
            let some = store.find(&filter, found.next, 500);
            found.entries.extend(some.entries);
            found.next = some.next;
            if found.next.is_none() {
                return found.entries.iter().map(|e| e.id).collect();
            }
        }
    };
    let app = Source::App { id: "org.example.Mail".into(), name: "Mail".into() };
    let store = Memory::default();
    (1..=1200).for_each(|id| store.hold(&entry(id, "news", app.clone(), vec![text(&["parcel"])])));
    assert_eq!(ids(&store, "parcel"), (201..=1200).rev().collect::<Vec<_>>());
    // Saved again and again, one of them counts once.
    (0..3000).for_each(|_| store.hold(&entry(1200, "news", app.clone(), vec![text(&["letter"])])));
    assert_eq!((ids(&store, "parcel").len(), ids(&store, "letter")), (999, vec![1200]));

    // Few large ones push out all of the others.
    let large = "x".repeat(900 << 10);
    (2001..=2009).for_each(|id| store.hold(&entry(id, "news", app.clone(), vec![text(&[&large])])));
    assert_eq!(ids(&store, ""), [2009, 2008]);
    store.remove(2009);
    store.hold(&entry(2010, "news", app.clone(), vec![text(&["back", "otpauth://totp/a?secret=MADEUP"])]));
    store.hold(&entry(2011, "OTPAUTH-MIGRATION://offline?data=MADEUP", app.clone(), vec![]));
    assert_eq!((ids(&store, ""), ids(&store, "madeup")), (vec![2008], vec![]));
    // There is room again after one was removed.
    store.hold(&entry(2012, "news", app, vec![text(&["parcel"])]));
    assert_eq!(ids(&store, ""), [2012, 2008]);
    store.clear();
    assert!(ids(&store, "").is_empty());
}
