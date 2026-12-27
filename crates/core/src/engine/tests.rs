//! The tests of the engine, with small providers made for them. Tests with the real ones are in `crates/assembly/tests`.
use super::*;
use crate::provider::Call;
use crate::{Icon, Kind, store::Memory};
use serde_json::{Value, json};

struct Echo;
impl Provider for Echo {
    fn id(&self) -> &str {
        "echo"
    }
    fn search(&self, q: &Query) -> Vec<Item> {
        vec![Item {
            id: q.text.clone(),
            title: q.text.clone(),
            subtitle: String::new(),
            icon: Icon::None,
            kind: Kind::Command,
            matched: vec![],
            score: 1,
            action: Action::Run(format!("echo {}", q.text)),
            more: vec![],
            choice: Default::default(),
            provider: String::new(),
        }]
    }
    fn commands(&self) -> Vec<CommandInfo> {
        ["echo", "count", "wait", "crash", "bar"].map(|n| CommandInfo { name: n.into(), usage: String::new(), about: String::new() }).into()
    }
    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        match call.name.as_str() {
            "echo" => out.text(&call.rest),
            "count" => {
                let b = out.block(Block::Output(vec![]));
                (0..12_000).for_each(|i| out.append(b, vec![Line::plain(&i.to_string())]));
            }
            "bar" => {
                let b = out.block(Block::Output(vec![Line::plain("start")]));
                (0..3000).for_each(|i| out.rewrite(b, (i > 0) as usize, vec![Line::plain(&format!("{i}%"))]));
                out.append(b, vec![Line::plain("end")]);
            }
            "wait" => {
                let (tx, rx) = std::sync::mpsc::channel();
                out.on_stop(move || tx.send(()).unwrap());
                rx.recv_timeout(Duration::from_secs(5)).map_err(|e| e.to_string())?;
            }
            _ => panic!("on purpose"),
        }
        Ok(())
    }
}

fn done(rx: &async_channel::Receiver<Event>, id: EntryId) -> (Entry, Vec<Line>) {
    let mut window: Vec<Line> = vec![];
    loop {
        match rx.recv_blocking().unwrap() {
            Event::Entry(e) if e.id == id => {
                if let Some(Block::Output(l)) = e.blocks.first() {
                    window = l.clone();
                }
                if e.state != State::Running {
                    return (Entry::clone(&e), window);
                }
            }
            Event::Lines { id: i, lines, dropped, replaced, .. } if i == id => {
                window.truncate(window.len() - replaced);
                window.extend(lines);
                window.drain(..dropped);
            }
            _ => {}
        }
    }
}

#[test]
fn runs_searches_stops_and_survives() {
    let (engine, rx) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Echo)]);
    for i in 0..50 {
        engine.search(&format!("q{i}"));
    }
    let last = engine.search("fire");
    let items = loop {
        if let Event::Results { search, items, whole: true } = rx.recv_blocking().unwrap()
            && search == last
        {
            break items;
        }
    };
    assert_eq!((items[0].title.as_str(), items[0].provider.as_str()), ("fire", "echo"));
    engine.search_again();
    assert!(matches!(rx.recv_blocking().unwrap(), Event::Results { search, items: again, .. } if search == last && again == items));

    engine.activate(&items[0], 0, Activation::default());
    assert_eq!(done(&rx, 1).0.text(), "fire");
    assert_eq!(engine.submit("  "), None);
    let (e, window) = done(&rx, engine.submit("count").unwrap());
    assert_eq!((window.len(), window[0].text().as_str(), e.text().lines().count()), (MAX_LINES, "2000", MAX_LINES));
    let (e, window) = done(&rx, engine.submit("bar").unwrap());
    assert_eq!((e.text().as_str(), window.len(), window[1].text().as_str()), ("start\n2999%\nend", 3, "2999%"));
    let id = engine.submit("wait").unwrap();
    engine.stop(id);
    assert_eq!(done(&rx, id).0.state, State::Stopped);
    for (line, part) in [("crash", "crashed"), ("nonsense x", "nonsense")] {
        let State::Failed(e) = done(&rx, engine.submit(line).unwrap()).0.state else { panic!() };
        assert!(e.contains(part), "{e}");
    }
    assert_eq!(engine.history(3), ["crash", "wait", "bar"], "what nobody knows isn't kept");
}

/// Commands for lines with pipes and aliases.
#[derive(Default)]
struct Words(Mutex<Vec<(u64, PageEvent)>>);
impl Provider for Words {
    fn id(&self) -> &str {
        "words"
    }
    fn commands(&self) -> Vec<CommandInfo> {
        ["say", "up", "args", "fail", "wait", "forget", "$"]
            .map(|n| CommandInfo { name: n.into(), usage: String::new(), about: String::new() })
            .into()
    }
    fn accepts(&self, line: &str) -> bool {
        line.starts_with('$') || line.starts_with(|c: char| c.is_ascii_digit())
    }
    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        match call.name.as_str() {
            "say" => out.text(&call.rest),
            "up" => out.text(&call.input.as_ref().ok_or("no input")?.to_uppercase()),
            "args" if call.activation.token.is_some() => out.text(&format!("token {:?}", call.activation.token)),
            "args" => out.text(&format!("{:?}", call.args)),
            "wait" => {
                while !out.stopped() {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            "forget" => out.forget(),
            "fail" => return Err("failed".into()),
            _ => out.text(&format!("<{}{}>", call.line, call.input.as_ref().map(|i| format!(" with {i}")).unwrap_or_default())),
        }
        Ok(())
    }
    fn hint(&self, line: &str) -> Option<String> {
        (line == "weather tokyo").then(|| "Type “plugin add weather” first".into())
    }
    fn page_event(&self, page: u64, event: PageEvent, _: &Activation) {
        self.0.lock().unwrap().push((page, event));
    }
}

#[test]
fn lines() {
    let aliases = [
        ("gs", "$ git status"),
        ("loud", "up"),
        ("both", "say x && up"),
        ("say", "say hello"),
        ("me", "me too"),
        ("a", "b b"),
        ("b", "a a"),
        ("bomb", "bomb1 && bomb1 && bomb1"),
        ("bomb1", "bomb2 && bomb2 && bomb2"),
        ("bomb2", "bomb3 && bomb3 && bomb3"),
        ("bomb3", "bomb4 && bomb4 && bomb4"),
        ("bomb4", "args 1 && args 2 && args 3"),
    ];
    let aliases = aliases.map(|(a, b)| (a.to_string(), b.to_string())).into();
    let config = crate::config::Config { aliases, ..Default::default() };
    let (engine, rx) = Engine::new(config, Arc::new(Memory::default()), vec![Arc::new(Words::default())]);
    let run = |line: &str| {
        let e = done(&rx, engine.submit(line).unwrap()).0;
        (e.text(), e.state)
    };
    for (line, text) in [
        (r#"args "a b"  c"#, r#"["a b", "c"]"#),
        ("args 1 | up | up", r#"["1"]"#),
        ("args 1 && args 2 | up && args 3", "[\"1\"]\n[\"2\"]\n[\"3\"]"),
        ("$ ls | wc && x \"", "<$ ls | wc && x \">"),
        ("1 + 1 | 2", "<1 + 1 | 2>"),
        ("args | $ cat | wc", "<$ cat | wc with []>"),
        // An alias takes what follows it, but not what comes after a sign.
        ("gs -s | up", "<$ GIT STATUS -S>"),
        ("say you | loud", "HELLO YOU"),
        ("say z | both", "x"),
    ] {
        let (got, state) = run(line);
        if line.ends_with("both") {
            // The input goes to the first command of the alias, so the second one has none.
            assert_eq!((got.as_str(), state), ("hello x\nNo input", State::Failed("No input".into())));
        } else {
            assert_eq!((got.as_str(), state), (text, State::Done), "{line}");
        }
    }
    for (line, part) in [
        ("say a | fail | up", "Failed"),
        ("fail && say a", "Failed"),
        ("args \"a", "never closed"),
        ("args a |", "after the last"),
        ("me", "“me too”"),
        ("a 1", "“a "),
        ("args|up", "space on both sides"),
        ("bomb", "more than 100"),
        ("wether tokyo", "isn't a command"),
        ("weather tokyo", "Type “plugin add weather” first"),
    ] {
        let State::Failed(e) = run(line).1 else { panic!("{line}") };
        assert!(e.contains(part), "{line}: {e}");
    }
    let token = Activation { token: Some("t".into()), ..Activation::default() };
    assert_eq!(done(&rx, engine.submit_with("args 1 | up", token).unwrap()).0.text(), "TOKEN SOME(\"T\")");
    // The first half of a pipe can be stopped too.
    let id = engine.submit("wait | up").unwrap();
    std::thread::sleep(Duration::from_millis(5));
    engine.stop(id);
    assert_eq!(done(&rx, id).0.state, State::Stopped);
    let id = engine.submit("forget").unwrap();
    while !matches!(rx.recv_blocking().unwrap(), Event::Removed(i) if i == id) {}
    while !engine.running().is_empty() {
        std::thread::yield_now();
    }
    assert!(engine.log(None, 1)[0].id < id);
}

/// Enter on a row of a list in the log, and the other actions in its menu.
#[test]
fn rows_in_the_log_find_their_provider() {
    struct Rows(&'static str);
    impl Provider for Rows {
        fn id(&self) -> &str {
            self.0
        }
        fn commands(&self) -> Vec<CommandInfo> {
            vec![CommandInfo { name: self.0.into(), usage: String::new(), about: String::new() }]
        }
        fn accepts(&self, line: &str) -> bool {
            line == "$ two"
        }
        fn run(&self, _: &Call, out: &Output) -> Result<(), String> {
            let row = |provider: &str| Item {
                id: String::new(),
                title: "row".into(),
                subtitle: String::new(),
                icon: Icon::None,
                kind: Kind::App,
                matched: vec![],
                score: 0,
                action: Action::Activate(json!(1)),
                more: vec![("More".into(), Action::Activate(json!(2)))],
                choice: Default::default(),
                provider: provider.into(),
            };
            let block = out.block(Block::List(vec![row("")]));
            out.block(Block::List(vec![row("two"), row("gone")]));
            out.set(block, Block::List(vec![row(""), row("")]));
            Ok(())
        }
        fn activate(&self, data: &Value, _: &Activation) -> Result<After, String> {
            Err(format!("{data} for {}", self.0))
        }
    }
    let (engine, rx) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Rows("one")), Arc::new(Rows("two"))]);
    let rows = |line: &str| -> Vec<Item> {
        let blocks = done(&rx, engine.submit(line).unwrap()).0.blocks;
        blocks.into_iter().flat_map(|b| if let Block::List(items) = b { items } else { vec![] }).collect()
    };
    let of = |items: &[Item]| items.iter().map(|i| i.provider.clone()).collect::<Vec<_>>();
    let all = rows("one && two");
    assert_eq!(of(&all), ["one", "one", "two", "gone", "two", "two", "two", "gone"]);
    assert_eq!(of(&rows("$ two")), ["one", "one", "two", "gone"], "the first one that accepts it");
    for (row, action, answer) in
        [(0, 0, "1 for one"), (0, 1, "2 for one"), (2, 0, "1 for two"), (3, 0, "isn't there"), (3, 1, "isn't there")]
    {
        engine.activate(&all[row], action, Activation::default());
        let start = Instant::now();
        let said = loop {
            match rx.try_recv() {
                Ok(Event::Entry(e)) => {
                    if let State::Failed(why) = &e.state {
                        break why.clone();
                    }
                }
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(1)),
            }
            assert!(start.elapsed() < Duration::from_secs(5), "Enter on row {row} did nothing");
        };
        assert!(said.contains(answer), "{row} {action}: {said}");
    }
}

/// Whatever way a page comes up, it brings the number of the press that it answers.
#[test]
fn a_page_knows_its_press() {
    #[derive(Default)]
    struct Opener(std::sync::OnceLock<std::sync::Weak<Engine>>);
    impl Opener {
        fn open(&self, press: u64) {
            self.0.get().unwrap().upgrade().unwrap().page("opener", Page { press, ..Page::default() });
        }
    }
    impl Provider for Opener {
        fn id(&self) -> &str {
            "opener"
        }
        fn start(&self, engine: std::sync::Weak<Engine>) {
            self.0.set(engine).unwrap();
        }
        fn commands(&self) -> Vec<CommandInfo> {
            vec![CommandInfo { name: "open".into(), usage: String::new(), about: String::new() }]
        }
        fn run(&self, call: &Call, _: &Output) -> Result<(), String> {
            self.open(call.activation.press);
            Ok(())
        }
        fn activate(&self, _: &Value, activation: &Activation) -> Result<After, String> {
            self.0.get().unwrap().upgrade().unwrap().submit_with("open", activation.clone());
            Ok(After::Stay)
        }
        fn page_event(&self, _: u64, _: PageEvent, activation: &Activation) {
            self.open(activation.press);
        }
    }
    let (engine, rx) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Opener::default())]);
    let takes = || loop {
        if let Event::Page(page) = rx.recv_blocking().unwrap() {
            return engine.takes(page.press);
        }
    };
    let press = || Activation { press: engine.press(), ..Activation::default() };
    let row = Item { action: Action::Activate(Value::Null), provider: "opener".into(), ..Echo.search(&Query::new("x")).remove(0) };
    let page = Page { provider: "opener".into(), ..Page::default() };
    engine.submit_with("open", press());
    assert!(takes(), "a line");
    engine.activate(&row, 0, press());
    assert!(takes(), "a result that starts a line");
    engine.page_event_with(&page, PageEvent::Button("b".into()), press());
    assert!(takes(), "a button on a page");
    // What nobody pressed never does, not even right after a press.
    press();
    engine.submit_from("open", Source::Timer);
    assert!(!takes(), "a timer");
    engine.submit_from("open", Source::Plugin { id: "x".into(), why: String::new() });
    assert!(!takes(), "a plugin in the background");
    engine.page_event(&page, PageEvent::Tab(0));
    assert!(!takes(), "an event without a press");
    let before = press();
    engine.closed();
    engine.submit_with("open", before);
    assert!(!takes(), "the window was hidden meanwhile");
}

/// `Engine::end` as the tools count on it to get rid of commands that ignore being stopped.
#[test]
fn the_end_has_an_order() {
    let (engine, _rx) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Echo)]);
    let out = engine.entry("deaf", Source::User);
    let (said, order) = std::sync::mpsc::channel();
    let (me, tell) = (Arc::downgrade(&engine), said.clone());
    out.on_stop(move || tell.send(("stop", me.upgrade().unwrap().ending())).unwrap());
    let me = Arc::downgrade(&engine);
    engine.at_end(move || said.send(("at_end", !me.upgrade().unwrap().running().is_empty())).unwrap());
    let start = Instant::now();
    engine.end();
    assert_eq!(order.try_iter().collect::<Vec<_>>(), [("stop", true), ("at_end", true)]);
    assert!(start.elapsed() >= Duration::from_millis(500) && start.elapsed() < Duration::from_secs(5));
}

#[test]
fn page_events_stay_in_order() {
    let words = Arc::new(Words::default());
    let (engine, _rx) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![words.clone()]);
    let page = Page { provider: "words".into(), id: 7, ..Page::default() };
    (0..500).for_each(|i| engine.page_event(&page, PageEvent::Tab(i)));
    while words.0.lock().unwrap().len() < 500 {
        std::thread::yield_now();
    }
    assert!(words.0.lock().unwrap().iter().enumerate().all(|(i, e)| *e == (7, PageEvent::Tab(i))));
}

#[test]
fn the_last_row_stays() {
    struct Many;
    impl Provider for Many {
        fn id(&self) -> &str {
            "many"
        }
        fn search(&self, q: &Query) -> Vec<Item> {
            let one = |score| Item { score, title: score.to_string(), ..Echo.search(q).remove(0) };
            [i32::MIN].into_iter().chain(0..300).map(one).collect()
        }
    }
    let (engine, rx) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Many)]);
    engine.search("x");
    let titles = loop {
        if let Event::Results { items, .. } = rx.recv_blocking().unwrap() {
            break items.into_iter().map(|i| i.title).collect::<Vec<_>>();
        }
    };
    assert_eq!((titles.len(), titles[0].as_str(), titles[199].as_str(), titles[200].as_str()), (201, "299", "100", "-2147483648"));
}

#[test]
fn lines_that_leave_no_trace() {
    struct Off;
    impl Provider for Off {
        fn id(&self) -> &str {
            "off"
        }
        fn keeps(&self, line: &str) -> bool {
            line != "echo off"
        }
    }
    let store = Arc::new(Memory::default());
    let (engine, rx) = Engine::new(Default::default(), store.clone(), vec![Arc::new(Echo), Arc::new(Off)]);
    for line in ["echo one", " echo two", "echo off", " wait"] {
        let id = engine.submit(line).unwrap();
        if line == " wait" {
            engine.stop(id);
        }
        assert_eq!(done(&rx, id).0.input, line.trim(), "the window shows all of them");
    }
    assert_eq!(engine.history(9), ["echo one"]);
    let saved: Vec<String> = store.load(None, 9).into_iter().map(|e| e.input).collect();
    assert_eq!(saved, ["echo off", "echo one"]);
    // Enter on a result is the same as typing its line.
    engine.search(" x");
    let items = loop {
        if let Event::Results { items, .. } = rx.recv_blocking().unwrap() {
            break items;
        }
    };
    assert_eq!(items[0].action, Action::Run(" echo  x".into()));
}

/// Lines that look for something private, and errors about a file. Reads everything that is on the disk afterwards.
#[test]
fn what_never_reaches_the_disk() {
    struct Secret;
    impl Provider for Secret {
        fn id(&self) -> &str {
            "secret"
        }
        fn commands(&self) -> Vec<CommandInfo> {
            ["look", "alias"].map(|n| CommandInfo { name: n.into(), usage: String::new(), about: String::new() }).into()
        }
        fn accepts(&self, line: &str) -> bool {
            line.starts_with('$')
        }
        fn private(&self, command: &str) -> bool {
            command.starts_with("look")
        }
        fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
            out.text(&call.rest);
            Ok(())
        }
    }
    let dir = crate::testing::Folder::new();
    let (store, problem) = crate::Database::open(&dir.0);
    assert_eq!(problem, None);
    let aliases = [
        ("l", "look"),
        ("ll", "echo 1 && l"),
        ("loop", "loop2 && loop2"),
        ("loop2", "echo 2"),
        ("shell", "$ curl https://ada:plover@a.example"),
    ]
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .into();
    let config = crate::config::Config { aliases, ..Default::default() };
    let (engine, rx) = Engine::new(config, Arc::new(store), vec![Arc::new(Echo), Arc::new(Secret)]);
    for line in [
        "look xyzzy", "l xyzzy", "ll xyzzy", "echo xyzzy && look 1", "echo 1 && look xyzzy", "look xyzzy | echo", "look \"xyzzy",
        "echo 1 && && l xyzzy", " echo xyzzy", "lo\u{1}ok xyzzy", "\u{1} echo xyzzy",
        // Whatever the command is: a key leaves no trace.
        "echo xyzzy HXDMVJECJJWSRB3H", "$ echo xyzzy -b hxdmvjecjjwsrb3h | sort", "loop xyzzy hxdm vjec jjws rb3h",
        // So does an address with a password, also in what an alias gets, and in the line of an alias.
        "echo https://ada:xyzzy@a.example/feed", "echo 1 && echo \"ftp://:xyzzy@a.example\"", "loop https://ada:xyzzy@a.example",
        "alias x = $ curl https://ada:xyzzy@a.example",
    ] {
        let clean = line.replace('\u{1}', "");
        assert!(!engine.keeps(&clean), "{line}");
        for source in [Source::User, Source::Timer] {
            assert_eq!(done(&rx, engine.submit_from(line, source).unwrap()).0.input, clean.trim(), "the window shows it");
        }
    }
    // In another place the word means nothing. A shell and an alias take the whole line as it is.
    // What is for the shell is kept, as shells do. An alias for such a line is no reason to hide its name.
    for line in [
        "echo look plugh", "echo \"1 && look plugh\"", "loop plugh", "$ echo && look plugh", "alias x = echo && look plugh",
        "$ curl https://ada:plover@a.example | sort", "shell",
    ] {
        assert!(engine.keeps(line) && !engine.has_key(line), "{line}");
        done(&rx, engine.submit(line).unwrap());
    }
    for kind in [Kind::File, Kind::Web] {
        let row = Item {
            kind,
            action: Action::Activate(Value::Null),
            provider: "secret".into(),
            ..Echo.search(&Query::new("xyzzy.pdf")).remove(0)
        };
        engine.activate(&row, 0, Activation::default());
        let failed = loop {
            if let Event::Entry(e) = rx.recv_blocking().unwrap()
                && e.input == "xyzzy.pdf"
                && e.state != State::Running
            {
                break e;
            }
        };
        assert!(matches!(&failed.state, State::Failed(why) if why.contains("can't be opened")));
    }
    // The engine takes the space away, and still knows what it was for.
    let failed = |line: &str| {
        let e = done(&rx, engine.submit(line).unwrap()).0;
        (engine.failed_privately(e.id), matches!(e.state, State::Failed(_)))
    };
    assert_eq!([failed(" echo && && 1"), failed(" echo")], [(true, true), (false, false)]);
    // What a provider starts later for such a line.
    let out = engine.launch(" echo", Source::User, Activation::default()).unwrap();
    assert!(out.private() && out.scratch().private() && !engine.entry("a", Source::Timer).private());
    engine.finish(&engine.private_entry("xyzzy", Source::Timer), Ok(()));
    engine.shared.store.flush();
    assert_eq!(engine.history(20).len(), 7);
    let files: Vec<Vec<u8>> = std::fs::read_dir(&dir.0).unwrap().map(|f| std::fs::read(f.unwrap().path()).unwrap()).collect();
    let on_disk = |word: &str| files.iter().any(|f| f.windows(word.len()).any(|w| w == word.as_bytes()));
    assert!(on_disk("plugh") && on_disk("ada:plover@") && !on_disk("xyzzy"));
}

/// Perhaps a password that was meant for another window. The store notes all that it ever gets, because what is deleted later can stay in
/// its files.
#[test]
fn lines_that_nobody_knows() {
    #[derive(Default)]
    struct Spy(Memory, Mutex<String>);
    impl Store for Spy {
        fn save(&self, entry: &Entry) {
            *self.1.lock().unwrap() += &format!("{entry:?}\n");
            self.0.save(entry);
        }
        fn typed(&self, line: &str) {
            *self.1.lock().unwrap() += &format!("typed {line}\n");
            self.0.typed(line);
        }
        fn load(&self, before: Option<EntryId>, limit: usize) -> Vec<Entry> {
            self.0.load(before, limit)
        }
        fn history(&self, limit: usize) -> Vec<String> {
            self.0.history(limit)
        }
        fn remove(&self, id: EntryId) {
            self.0.remove(id);
        }
        fn clear(&self) {
            self.0.clear();
        }
        fn forget(&self, line: Option<&str>) {
            self.0.forget(line);
        }
    }
    /// Its hint and what it accepts may break.
    struct Broken;
    impl Provider for Broken {
        fn id(&self) -> &str {
            "broken"
        }
        fn hint(&self, line: &str) -> Option<String> {
            assert!(!line.contains("broken"));
            None
        }
    }
    let aliases = [
        ("two", "say 1 && up"),
        ("typo", "sya"),
        ("deep", "say 1 && typo"),
        ("long", "two && two && two && two && two"),
        ("longer", "long && long && long && long && long"),
        ("longest", "longer && longer && longer"),
        ("me", "me"),
        ("say", "say hello"),
    ];
    let aliases = aliases.map(|(a, b)| (a.to_string(), b.to_string())).into();
    let store = Arc::new(Spy::default());
    let providers: Vec<Arc<dyn Provider>> = vec![Arc::new(Words::default()), Arc::new(Broken)];
    let (engine, rx) = Engine::new(crate::config::Config { aliases, ..Default::default() }, store.clone(), providers);
    for line in [
        "xyzzy", "xyzzy one two", "Say xyzzy", "say 1 && xyzzy", "xyzzy && say 1", "say 1 | xyzzy | up", "say 1 && fail && xyzzy",
        "typo xyzzy", "deep xyzzy", "say|xyzzy", "xyzzy&&say", "say \"xyzzy", "say xyzzy |", "say xyzzy && && say 1", "| xyzzy",
        "me xyzzy", "xyzzy $ ls", "xyzzy\n", "say 1 && weather tokyo && xyzzy", "broken xyzzy",
    ] {
        assert!(engine.keeps(line), "{line}: the arrow key brings it back");
        for source in [Source::User, Source::Timer] {
            let e = done(&rx, engine.submit_from(line, source).unwrap()).0;
            assert!(e.input == line.trim() && matches!(e.state, State::Failed(_)), "the window shows it: {e:?}");
            assert!(engine.failed_privately(e.id), "but only the log does");
        }
    }
    // Nobody can say what is in this one: it runs too many commands. So the arrow key leaves it out too.
    assert!(!engine.keeps("longest xyzzy"));
    done(&rx, engine.submit("longest xyzzy").unwrap());
    assert_eq!((store.1.lock().unwrap().as_str(), engine.history(9).len(), engine.log(None, 9).len()), ("", 0, 0));
    // These have somebody who runs them, or who knows what to do about them.
    let known = [
        "say 1", "two 1", "say a | up", "say \"xyzzy && sya\"", "$ xyzzy | sya", "say 1 && $ xyzzy && sya", "$xyzzy", "2 && xyzzy",
        "weather tokyo", "say 1 && weather tokyo", "long 1", "fail xyzzy",
    ];
    for line in known {
        let e = done(&rx, engine.submit(line).unwrap()).0;
        assert!(!engine.failed_privately(e.id), "{line}");
    }
    let saved: Vec<String> = engine.log(None, 99).into_iter().rev().map(|e| e.input).collect();
    assert_eq!(saved, known);
    assert_eq!(engine.history(99).into_iter().rev().collect::<Vec<_>>(), known);
}

#[test]
fn asked_again_at_once() {
    /// Takes its time when it is asked again.
    struct Again;
    impl Provider for Again {
        fn id(&self) -> &str {
            "again"
        }
        fn search(&self, q: &Query) -> Vec<Item> {
            if q.round > 0 {
                std::thread::sleep(PATIENCE * 3);
            }
            Echo.search(&Query::new(&q.round.to_string()))
        }
    }
    let (engine, rx) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Again)]);
    let next = || match rx.recv_blocking().unwrap() {
        Event::Results { items, whole, .. } => (items.iter().map(|i| i.title.clone()).collect::<Vec<_>>(), whole),
        other => panic!("{other:?}"),
    };
    engine.search("x");
    while next() != (vec!["0".into()], true) {}
    std::thread::sleep(PATIENCE / 2);
    engine.search_again();
    let start = Instant::now();
    // The timer of the first round goes off now. It must not show anything, and what was there stays until there is something new.
    assert_eq!((next(), start.elapsed() >= PATIENCE), ((vec!["0".into()], false), true));
    assert_eq!(next(), (vec!["1".into()], true));
}

#[test]
fn a_stuck_provider_holds_nothing_back() {
    struct Stuck(Mutex<std::sync::mpsc::Receiver<()>>);
    impl Provider for Stuck {
        fn id(&self) -> &str {
            "stuck"
        }
        fn search(&self, _: &Query) -> Vec<Item> {
            let _ = self.0.lock().unwrap().recv_timeout(Duration::from_secs(10));
            vec![]
        }
    }
    let (go, wait) = std::sync::mpsc::channel();
    let (engine, rx) =
        Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Stuck(Mutex::new(wait))), Arc::new(Echo)]);
    for text in ["a", "b"] {
        let (number, before) = (engine.search(text), Instant::now());
        let title = loop {
            let Event::Results { search, items, whole } = rx.recv_blocking().unwrap() else { panic!() };
            assert_eq!((search, whole), (number, false));
            // On a busy machine the other one may be late too.
            if let Some(first) = items.first() {
                break first.title.clone();
            }
        };
        assert_eq!(title, text);
        assert!(before.elapsed() < Duration::from_secs(2));
    }
    go.send(()).unwrap();
    drop(go);
    assert!(matches!(rx.recv_blocking().unwrap(), Event::Results { search: 2, whole: true, .. }));
}

#[test]
fn text_is_cleaned() {
    assert_eq!(Line::plain("a\x1b[31m\tb\u{202e}c\r\n").text(), "a[31m    bc");
    let same = [
        "Firefox", "Firefox\u{200b}", "Fire\u{ad}fox", "\u{200f}Firefox", "Fire\u{2028}fox", "\u{3164}Firefox", "Firefox\u{e0041}",
        "\u{2067}Firefox", "Fire\u{200d}fox", "Fire\u{200c}fox", "Firefox\u{fe0f}", "Fire\u{34f}fox", "\u{feff}Firefox",
        "Firefox\u{200d}\u{200d}",
    ];
    assert!(same.iter().all(|s| Line::plain(s).text() == "Firefox"));
    // Persian, Hindi, a family, a flag, the flag of Wales, a heart, a key, Arabic with a mark, Korean, Chinese.
    for whole in [
        "می\u{200c}خواهم", "क्\u{200d}ष", "👨\u{200d}👩\u{200d}👧", "🏳\u{fe0f}\u{200d}🌈",
        "🏴\u{e0067}\u{e0062}\u{e0077}\u{e006c}\u{e0073}\u{e007f}", "❤\u{fe0f}", "1\u{fe0f}\u{20e3}", "مُحَمَّد", "한국어", "火狐 é",
    ] {
        assert_eq!(Line::plain(whole).text(), whole);
    }
    assert_eq!(Line::plain("👨\u{200d}\u{200d}👩\u{200c}👧 می\u{200c}").text(), "👨\u{200d}👩👧 می", "one joiner is enough");
}

/// Two that know about times, and one of them crashes when it is asked for a backup.
struct Dated(&'static str, Mutex<Vec<BTreeMap<String, f32>>>);
impl Provider for Dated {
    fn id(&self) -> &str {
        self.0
    }
    fn due(&self, from: i64, _to: i64) -> Vec<crate::Due> {
        let one = |title: &str, at, whole_day| crate::Due {
            id: title.into(),
            title: title.into(),
            kind: crate::DueKind::Event,
            from: from + at,
            to: None,
            whole_day,
            note: String::new(),
            source: self.0.into(),
            provider: String::new(),
            action: None,
        };
        if self.0 == "a" { vec![one("late", 9, false), one("early", 0, false)] } else { vec![one("all day", 0, true)] }
    }
    fn save(&self, folder: &std::path::Path) -> Result<Option<String>, String> {
        assert!(self.0 == "a", "on purpose");
        std::fs::write(folder.join("data"), "1").map_err(|e| e.to_string())?;
        Ok(Some("the keys stay here".into()))
    }
    fn restore(&self, folder: &std::path::Path, _: &[String], _: &Keep) -> Result<Option<String>, String> {
        std::fs::read_to_string(folder.join("data")).map(Some).map_err(|e| e.to_string())
    }
    fn answer(&self, what: &str, data: &serde_json::Value) -> Option<Result<serde_json::Value, String>> {
        (what == "name").then(|| Ok(json!(format!("{} {data}", self.0))))
    }
    fn values(&self, values: &BTreeMap<String, f32>) {
        self.1.lock().unwrap().push(values.clone());
    }
}

#[test]
fn what_all_providers_share() {
    let (a, b) = (Arc::new(Dated("a", Mutex::default())), Arc::new(Dated("b", Mutex::default())));
    let mut config = crate::config::Config::default();
    config.window.lines = crate::config::Lines::Log; // Where the window shows them. The page `status` has a test of its own.
    let (engine, rx) = Engine::new(config, Arc::new(Memory::default()), vec![a.clone(), b]);
    let due: Vec<_> = engine.due(100, 200).into_iter().map(|d| format!("{} of {}", d.title, d.provider)).collect();
    assert_eq!(due, ["all day of b", "early of a", "late of a"]);

    // Lines above the log: only a change is told.
    let line = |text: &str| Some((Line::plain(text), None));
    let told = |rx: &async_channel::Receiver<Event>| match rx.try_recv() {
        Ok(Event::Status(all)) => Some(all.iter().map(|s| format!("{}: {}", s.id, s.line.text())).collect::<Vec<_>>().join(", ")),
        _ => None,
    };
    engine.status("plugins", "rain", line("dry"));
    engine.status("plugins", "todo", line("2 open"));
    engine.status("plugins", "rain", line("wet"));
    engine.status("plugins", "rain", line("wet"));
    engine.status("plugins", "rain", None);
    engine.status("plugins", "rain", None);
    let all: Vec<_> = std::iter::from_fn(|| told(&rx)).collect();
    assert_eq!(all, ["rain: dry", "rain: dry, todo: 2 open", "rain: wet, todo: 2 open", "todo: 2 open"]);

    // Numbers for shaders.
    [Some(0.5), Some(0.5), Some(0.7), None, None].into_iter().for_each(|v| engine.give("rain", v));
    let heard: Vec<_> = a.1.lock().unwrap().iter().map(|v| v.get("rain").copied()).collect();
    assert_eq!(heard, [Some(0.5), Some(0.7), None]);

    // One part asks for what another has.
    assert_eq!(engine.request("name", &json!(1)), Ok(json!("a 1")));
    assert_eq!(engine.request("reminders", &json!(null)), Err("nobody here has reminders".into()));

    // Never on the disk and never for a plugin, wherever it stands in the line.
    for line in [
        "otpauth://totp/x?secret=ABC", "$ echo 'OTPAUTH://x'", "echo a | cat && qr otpauth-migration://offline?data=x",
        "feeds add https://ada:x@a.example",
    ] {
        assert!(engine.secret(line) && !engine.keeps(line), "{line}");
    }
    assert!(!engine.secret(" what is otpauth") && !engine.secret_so_far(" what is otpauth"));
    // Half of a password only counts until the line is finished, or a mistyped port would never be kept.
    let half = "feeds add https://ada:plo";
    assert!(engine.secret_so_far(half) && !engine.secret(half) && engine.keeps(half));
    assert!(engine.secret_so_far("otpauth://totp/x?secret=ABC"));

    // Complete from the start, then a newer version in its place. The private one isn't saved.
    let app = || crate::Source::App { id: "mail".into(), name: "Mail".into() };
    let id = engine.post(None, "", app(), vec![Block::Text(vec![Line::plain("one")])], true);
    assert_eq!(engine.post(Some(id), "", app(), vec![], true), id);
    let entries = std::iter::from_fn(|| rx.try_recv().ok()).filter_map(|e| if let Event::Entry(e) = e { Some(e) } else { None });
    assert_eq!(entries.map(|e| (e.id, e.blocks.len(), e.state.clone())).collect::<Vec<_>>(), [(id, 1, State::Done), (id, 0, State::Done)]);

    // A backup: one that crashes doesn't stop the others.
    let place = std::env::temp_dir().join(format!("launcher-save-{}", std::process::id()));
    let folder = |id: &str| std::fs::create_dir_all(place.join(id)).map(|_| place.join(id)).map_err(|e| e.to_string());
    let saved = engine.save(folder);
    assert_eq!(saved[0], ("a".into(), Ok(Some("the keys stay here".into()))));
    assert!(saved[1].1.is_err());
    let back = engine.restore(|id| Some((place.join(id), vec![], Keep::default())).filter(|(f, ..)| f.join("data").exists()));
    assert_eq!(back, [("a".into(), Ok(Some("1".into())))]);
    assert_eq!((engine.look("a", &place), engine.look("x", &place).is_err()), (Ok(vec![]), true));
    std::fs::remove_dir_all(&place).unwrap();
}

/// A keyring that is locked until somebody has asked the user, who says yes or no. The last one: it asks before it removes something.
struct Shut(Mutex<bool>, bool, bool);
impl crate::Secrets for Shut {
    fn get(&self, _: &str, _: &str) -> Result<Option<crate::Secret>, String> {
        std::thread::sleep(Duration::from_millis(600)); // Somebody reads the question.
        *self.0.lock().unwrap() = !self.1;
        if self.1 { Ok(None) } else { Err("no".into()) }
    }
    fn set(&self, _: &str, _: &str, _: &crate::Secret) -> Result<(), String> {
        Ok(())
    }
    fn remove(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn names(&self, _: &str) -> Result<Vec<String>, String> {
        Ok(vec![])
    }
    fn locked(&self, _: &str) -> Result<bool, String> {
        Ok(*self.0.lock().unwrap())
    }
    fn confirms(&self) -> bool {
        self.2
    }
}

/// Is slow to hear that the window has gone.
struct Late(Arc<AtomicBool>);
impl Provider for Late {
    fn id(&self) -> &str {
        "late"
    }
    fn closed(&self) {
        std::thread::sleep(Duration::from_millis(100));
        self.0.store(true, Ordering::SeqCst);
    }
}

/// The window is away while the keyring asks, and comes back only if there is something to show.
#[test]
fn the_window_steps_aside_for_the_keyring() {
    for (visible, shut, confirms, yes, want) in [
        (true, true, false, true, (Some(7), "hide ask reveal")),
        (true, true, false, false, (None, "hide ask")),
        (true, false, false, true, (Some(3), "ask")),
        (false, true, false, true, (Some(3), "ask")),
        (true, false, true, true, (Some(7), "hide ask reveal")),
        (true, false, true, false, (None, "hide ask")),
    ] {
        let heard = Arc::new(AtomicBool::new(false));
        let (engine, rx) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Late(heard.clone()))]);
        let (secrets, told) = (Shut(Mutex::new(shut), yes, confirms), Arc::new(Mutex::new(vec![])));
        if visible {
            engine.opened();
        }
        let window = std::thread::spawn({
            let (engine, told) = (Arc::downgrade(&engine), told.clone());
            move || {
                while let Ok(event) = rx.recv_blocking() {
                    match event {
                        Event::Hide => {
                            told.lock().unwrap().push("hide");
                            engine.upgrade().unwrap().closed();
                        }
                        Event::Reveal(shown) => {
                            told.lock().unwrap().push("reveal");
                            shown.send(7).unwrap();
                        }
                        Event::Quit => return,
                        _ => {}
                    }
                }
            }
        });
        let work = || {
            assert!(!engine.visible() || !(shut || confirms));
            assert_eq!(heard.load(Ordering::SeqCst), visible && (shut || confirms), "everybody has heard it before the keyring asks");
            told.lock().unwrap().push("ask");
            crate::Secrets::get(&secrets, "codes", "mail")
        };
        let (result, press) =
            if confirms { engine.out_of_keyring(&secrets, "codes", 3, work) } else { engine.with_keyring(&secrets, "codes", 3, work) };
        engine.send(Event::Quit);
        window.join().unwrap();
        assert_eq!((press, told.lock().unwrap().join(" ").as_str()), want);
        assert_eq!(result.is_ok(), yes);
    }
}
