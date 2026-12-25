//! Tests: what was typed, when it rings, and what is left after a restart.
use super::list::digits;
use super::*;
use launcher_core::{Activation, Database, Entry, State, store::Memory};
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
use std::process::Command;
use std::time::{Duration, Instant};

mod clocks;
mod reminders;

fn saved(what: What, start: i64, due: i64) -> Saved {
    Saved { name: "tea".into(), line: "x".into(), start, ..commands::new(what, due, Clock { wall: start, steady: 0 }) }
}

#[test]
#[rustfmt::skip]
fn what_was_typed() {
    for (text, want) in [
        ("10m tea", Some((600, "tea"))), ("1 h 30 min big roast", Some((5400, "big roast"))), ("tea 10m", Some((600, "tea"))), ("5", Some((300, ""))), ("5 tea", Some((300, "tea"))),
        ("1:30 Eggs", Some((90, "Eggs"))), ("1:00:05", Some((3605, ""))), ("for 10 minutes", Some((600, ""))), ("1.5h", Some((5400, ""))), ("2 days", Some((172800, ""))),
        ("half an hour nap", Some((1800, "nap"))),
        ("90s 4 cups", Some((90, "4 cups"))), ("tea", None), ("0", None), ("", None), ("99999999999999999999", None), ("1:99", None), ("-5m", None), ("2 years", None),
    ] {
        assert_eq!(timer(text), want.map(|(s, n)| (s, n.to_string())), "{text}");
    }
    assert_eq!([5, 65, 3725].map(digits), ["0:05", "1:05", "1:02:05"]);
}

#[test]
fn random_lines() {
    const PIECES: &[&str] = &[
        "5", "10", ":", " ", " ", " ", "m", "h", "min", "month", "for", "in", "at", "to", "me", "tomorrow", "24 dec", "friday", "9:00",
        "99999999999", "-", ".", "é", "\"", "pm", "years", "half an hour",
    ];
    let (mut seed, mut found) = (5u64, 0);
    for _ in 0..20_000 {
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let line: String = (0..1 + next(10)).map(|_| PIECES[next(PIECES.len())]).collect();
        if let Some((seconds, _)) = timer(&line) {
            assert!((1..=366 * 86400).contains(&seconds), "{line}");
            found += 1;
        }
    }
    assert!(found > 500, "{found}");
}

struct Test {
    engine: Arc<Engine>,
    events: async_channel::Receiver<Event>,
    timers: Arc<Timers>,
    file: PathBuf,
}

impl Test {
    fn new(file: PathBuf) -> Test {
        let (engine, events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        let timers = Timers::new(file.clone());
        timers.start(Arc::downgrade(&engine));
        Test { engine, events, timers, file }
    }
    fn begin(&self, line: &str) -> std::thread::JoinHandle<Result<(), String>> {
        let (engine, timers, line) = (self.engine.clone(), self.timers.clone(), line.to_string());
        std::thread::spawn(move || {
            let out = engine.entry(&line, Source::User);
            let result = timers.run(&call(&line), &out);
            engine.finish(&out, result.clone());
            result
        })
    }
    fn run(&self, line: &str) -> Result<String, String> {
        self.begin(line).join().unwrap().map(|()| self.entry(line).text())
    }
    /// The last one of this line. A thread that goes on with a timer may have made another one since.
    fn entry(&self, line: &str) -> Entry {
        self.engine.log(None, 50).into_iter().find(|e| e.input == line).unwrap()
    }
    fn newest(&self) -> Entry {
        self.engine.log(None, 1).remove(0)
    }
    fn notes(&self) -> Vec<String> {
        std::iter::from_fn(|| self.events.try_recv().ok())
            .filter_map(|e| if let Event::Notify { title, .. } = e { Some(title) } else { None })
            .collect()
    }
    fn saved(&self) -> Vec<String> {
        let all: Vec<Saved> = serde_json::from_slice(&std::fs::read(&self.file).unwrap()).unwrap();
        all.into_iter().map(|s| s.name).collect()
    }
}

impl Drop for Test {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.file.parent().and_then(|p| p.parent()).unwrap());
    }
}

fn call(line: &str) -> Call {
    let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
    Call { line: line.into(), name: name.into(), rest: rest.into(), ..Call::default() }
}
fn file(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("timers-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder.join("deeper/timers.json")
}
fn wait(until: impl Fn() -> bool) {
    let start = Instant::now();
    while !until() {
        assert!(start.elapsed() < Duration::from_secs(5), "waited too long");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn counts_and_rings_once() {
    let t = Test::new(file("ring"));
    t.engine.opened();
    let start = Instant::now();
    let running = t.begin("timer 2s tea");
    wait(|| !t.engine.running().is_empty() && t.file.exists());
    assert_eq!(t.saved(), ["tea"]);
    running.join().unwrap().unwrap();
    assert!((1950..2400).contains(&start.elapsed().as_millis()), "{:?}", start.elapsed());
    // The same entry says so, there is no second one.
    let log = t.engine.log(None, 10);
    assert_eq!((log.len(), &log[0].state, log[0].blocks.len()), (1, &State::Done, 2));
    assert!(log[0].text().starts_with("Tea: time is up\n2 s from "), "{}", log[0].text());
    // The window saw it count.
    let mut seen = vec![];
    let mut notes = 0;
    while let Ok(event) = t.events.try_recv() {
        match event {
            Event::Entry(e) => {
                if let Some(Block::Big(b)) = e.blocks.first()
                    && seen.last() != Some(b)
                {
                    seen.push(b.clone())
                }
            }
            Event::Notify { title, .. } => {
                assert_eq!(title, "Tea");
                notes += 1
            }
            _ => {}
        }
    }
    assert_eq!((seen, notes), (vec!["0:02".into(), "0:01".into()], 1));
    assert!(t.saved().is_empty());

    // After another command on the same line, whose answer stays.
    let out = t.engine.entry("calc 6*7 && timer 1s", Source::User);
    out.big("42");
    t.timers.run(&call("timer 1s"), &out).unwrap();
    assert!(t.newest().text().starts_with("42\n1 s timer: time is up\n1 s from "), "{}", t.newest().text());
}

/// The thread gets its turn only after somebody has set a new timer. That one is not from before the restart.
#[test]
fn a_timer_before_the_thread() {
    let path = file("early");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let now = Clock::now().wall;
    std::fs::write(&path, serde_json::to_vec(&[saved(What::Timer, now, now + 3_600_000)]).unwrap()).unwrap();
    let (engine, events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
    let timers = Timers::new(path.clone());
    // What `start` does, in slow motion.
    assert!(timers.engine.set(Arc::downgrade(&engine)).is_ok());
    let again = timers.load();
    let t = Test { engine, events, timers, file: path };
    let early = t.begin("timer 1h early");
    wait(|| t.timers.list.lock().unwrap().pending.iter().any(|p| p.live.is_some()));
    let me = t.timers.clone();
    std::thread::spawn(move || me.work(again));
    wait(|| t.timers.list.lock().unwrap().pending.iter().all(|p| p.live.is_some()));
    std::thread::sleep(Duration::from_millis(100));
    assert!(!early.is_finished(), "its command ended, and the count stands still");
    let log = t.engine.log(None, 10);
    assert!(log.len() == 2 && log.iter().all(|e| e.state == State::Running), "{log:?}");
    t.timers.run(&call("timer stop all"), &t.engine.entry("timer stop all", Source::User)).unwrap();
    early.join().unwrap().unwrap();
}

#[test]
fn lists_and_stops() {
    let t = Test::new(file("list"));
    assert_eq!(t.run("timer").unwrap(), "No timers and no reminders");
    assert!(t.run("timer stop").unwrap_err().contains("Nothing to stop"));
    assert!(t.run("timer soon").unwrap_err().contains("timer 10m tea"));
    assert!(t.run("remind 15:30").unwrap_err().contains("what to remind"));
    assert!(t.run("remind 2020-01-01 x").unwrap_err().contains("already passed"));
    let (tea, watch) = (t.begin("timer 1h tea"), t.begin("stopwatch"));
    wait(|| t.timers.list.lock().unwrap().pending.iter().filter(|p| p.live.is_some()).count() == 2);
    assert!(t.run("remind in 3 days Water plants").unwrap().starts_with("Water plants\nAt "));
    let all = t.run("timer list").unwrap();
    assert_eq!(all, "Stopwatch\nTea\nWater plants");
    assert!(t.run("timer stop").unwrap_err().contains("several"));
    assert!(t.run("timer stop coffee").unwrap_err().contains("coffee"));
    assert_eq!(t.run("timer stop Tea").unwrap(), "Stopped: Tea");
    tea.join().unwrap().unwrap();
    // Stopping its entry stops it too.
    let id = t.engine.running()[0];
    t.engine.stop(id);
    watch.join().unwrap().unwrap();
    assert_eq!(t.saved(), ["Water plants"]);
    assert_eq!(t.run("timer stop all").unwrap(), "Stopped: Water plants");
    assert!(t.saved().is_empty() && t.notes().is_empty());
}

/// Reads everything in the state folder but the file of timers.
#[test]
fn private_ones_stay_out_of_the_log() {
    let path = file("private");
    let folder = path.parent().unwrap();
    std::fs::create_dir_all(folder).unwrap();
    let start = || {
        // The threads of the engine before this one need a moment to let go of the log.
        let since = Instant::now();
        let store = loop {
            let (store, problem) = Database::open(folder);
            let Some(why) = problem else { break store };
            assert!(since.elapsed() < Duration::from_secs(5), "{why}");
            std::thread::sleep(Duration::from_millis(10));
        };
        let tools = crate::Tools::new(path.clone(), crate::Shell::new("/bin/sh".into(), folder.into()));
        Engine::new(Default::default(), Arc::new(store), vec![Arc::new(tools)])
    };
    let found = || {
        let files = std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()).filter(|f| *f != path);
        let files: Vec<Vec<u8>> = files.map(|f| std::fs::read(f).unwrap().to_ascii_lowercase()).collect();
        ["plugh", "xyzzy"].map(|word| files.iter().any(|f| f.windows(word.len()).any(|w| w == word.as_bytes())))
    };
    let read = || serde_json::from_slice::<Vec<serde_json::Value>>(&std::fs::read(&path).unwrap_or_default()).unwrap_or_default();
    type Events = async_channel::Receiver<Event>;
    let rings = |events: &Events| while !matches!(events.recv_blocking().unwrap(), Event::Notify { .. }) {};
    let done = |events: &Events, line: &str| loop {
        if let Event::Entry(e) = events.recv_blocking().unwrap()
            && e.input == line
            && e.state != State::Running
        {
            break e;
        }
    };

    let (engine, events) = start();
    engine.submit(" timer 1s xyzzy").unwrap();
    rings(&events);
    for line in [" timer 1h xyzzy one", " remind tomorrow 9:00 xyzzy two", " stopwatch xyzzy three", "timer 1h plugh"] {
        engine.submit(line).unwrap();
    }
    wait(|| read().len() == 4);
    for line in ["timer", "timer stop xyzzy", "timer stop xyzzy two"] {
        engine.submit(line).unwrap();
        done(&events, line);
    }
    engine.end();
    assert_eq!(found(), [true, false]);
    drop(engine);

    // The time of one is over before the restart. Another one is written as older versions did it.
    let mut all = read();
    assert_eq!(all.len(), 3);
    for one in &mut all {
        match one["name"].as_str().unwrap() {
            "xyzzy one" => one["due"] = one["start"].clone(),
            "plugh" => assert_eq!(one.as_object_mut().unwrap().remove("private"), Some(false.into())),
            _ => {}
        }
    }
    std::fs::write(&path, serde_json::to_vec(&all).unwrap()).unwrap();
    let (engine, events) = start();
    rings(&events);
    engine.submit("timer").unwrap();
    let list = done(&events, "timer");
    let Some(Block::List(rows)) = list.blocks.first() else { panic!("{list:?}") };
    assert_eq!(rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Xyzzy three", "Plugh"]);
    engine.submit("timer stop all").unwrap();
    done(&events, "timer stop all");
    engine.activate(&rows[0], 1, Activation::default());
    done(&events, "timer stop xyzzy three");
    engine.end();
    assert_eq!(found(), [true, false]);
    let _ = std::fs::remove_dir_all(folder.parent().unwrap());
}

/// Runs itself again as a process of its own, because it changes a limit.
#[test]
fn a_restart_without_room_for_threads() {
    if std::env::var_os("ALONE").is_none() {
        let (mut me, name) = (Command::new(std::env::current_exe().unwrap()), "timers::tests::a_restart_without_room_for_threads");
        let out = me.args([name, "--exact", "--nocapture"]).env("ALONE", "1").output().unwrap();
        let said = [out.stdout, out.stderr].map(|s| String::from_utf8_lossy(&s).into_owned()).concat();
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
        return;
    }
    let path = file("shortage");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let now = Clock::now().wall;
    let mut all = vec![saved(What::Timer, now, now + 1500), saved(What::Timer, now, now + 3_600_000)];
    all[1].name = "roast".into();
    std::fs::write(&path, serde_json::to_vec(&all).unwrap()).unwrap();
    let (engine, events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
    let timers = Timers::new(path.clone());
    // What `start` does, only that there is no room any more when its thread gets its turn.
    assert!(timers.engine.set(Arc::downgrade(&engine)).is_ok());
    let (again, me, (go, start)) = (timers.load(), timers.clone(), channel());
    std::thread::spawn(move || {
        start.recv().unwrap();
        me.work(again);
    });
    let t = Test { engine, events, timers, file: path };
    let before = getrlimit(Resource::Nproc);
    setrlimit(Resource::Nproc, Rlimit { current: Some(1), ..before }).unwrap();
    assert!(std::thread::Builder::new().spawn(|| ()).is_err(), "the test itself doesn't work here");
    go.send(()).unwrap();
    wait(|| t.notes() == ["Tea"]);
    setrlimit(Resource::Nproc, before).unwrap();
    assert!(t.newest().text().starts_with("Tea: time is up"), "{}", t.newest().text());
    assert_eq!(t.saved(), ["roast"]);
    assert_eq!(t.run("timer stop roast").unwrap(), "Stopped: Roast");
}

#[test]
fn survives_a_restart() {
    let path = file("restart");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let now = Clock::now().wall;
    let mut all = vec![
        saved(What::Timer, now - 7_200_000, now - 3_600_000),
        saved(What::Reminder, now, now + 700),
        saved(What::Timer, now, now + 3_600_000),
    ];
    all[1].name = "call".into();
    std::fs::write(&path, serde_json::to_vec(&all).unwrap()).unwrap();
    let t = Test::new(path.clone());
    wait(|| t.saved().len() == 1);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(t.notes(), ["Tea", "Call"]);
    let log = t.engine.log(None, 10);
    assert!(log.iter().any(|e| e.text().contains("time is up") && e.text().ends_with(", 1 h ago")), "{log:?}");
    assert!(log.iter().any(|e| e.state == State::Running && e.source == Source::Timer));

    // Quitting is not stopping.
    t.engine.end();
    wait(|| t.engine.running().is_empty());
    assert_eq!(t.saved().len(), 1);

    std::fs::write(&path, "{ not json").unwrap();
    let t = Test::new(path.clone());
    assert_eq!(t.run("timer").unwrap(), "No timers and no reminders");
    assert_eq!(std::fs::read(path.with_extension("broken")).unwrap(), b"{ not json");
}
