//! How much of a processor core the launcher itself needs for what plugins ask, in a program of its own.
mod common;
use common::{Launcher, folder};
use launcher_core::Event;
use launcher_plugins::Http;
use std::time::{Duration, Instant};

fn used() -> Duration {
    let of = |t: libc::timeval| Duration::new(t.tv_sec as u64, t.tv_usec as u32 * 1000);
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    of(u.ru_utime) + of(u.ru_stime)
}

fn threads() -> std::collections::BTreeMap<String, u64> {
    let mut all = std::collections::BTreeMap::new();
    for t in std::fs::read_dir("/proc/self/task").unwrap().flatten() {
        let read = |f: &str| std::fs::read_to_string(t.path().join(f)).unwrap_or_default();
        let ns: u64 = read("schedstat").split(' ').next().and_then(|n| n.parse().ok()).unwrap_or(0);
        *all.entry(format!("{} {}", t.file_name().to_string_lossy(), read("comm").trim())).or_default() += ns / 1_000_000;
    }
    all
}

/// How much of a core the launcher needs in this time, in percent, with a window that takes what comes sixty times a second.
fn busy(l: &Launcher, time: Duration) -> (f64, usize) {
    let (start, before, mut seen) = (Instant::now(), used(), 0);
    while start.elapsed() < time {
        while l.events.try_recv().is_ok() {
            seen += 1;
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    ((used() - before).as_secs_f64() / start.elapsed().as_secs_f64() * 100.0, seen)
}

/// A page that does this 180 times in each picture. `n` says how often it did.
fn install(l: &Launcher, id: &str, call: &str) {
    let lua = format!(
        "big = string.rep(string.rep('x', 80) .. '\\n', 25)
         db.exec('create table if not exists t (a)')
         local i = 0
         command('show-{id}', function()
           p = {{ title = '{id}', screen = true, every = 0.034, cards = {{ {{ id = 'g', grid = 'x' }} }},
             on = {{ tick = function() for _ = 1, 180 do i = i + 1 {call} end store.set('n', i) end }} }}
           page.open(p)
         end)
         command('n-{id}', function() return tostring(store.get('n') or 0) end)"
    );
    let commands = format!("[[command]]\nname = 'show-{id}'\n[[command]]\nname = 'n-{id}'\n[permissions.notify]\nwhy = 'x'\n");
    l.install(id, &commands, &[("main.lua", &lua)]);
    l.text(&format!("plugin allow {id}"));
}
fn show(l: &Launcher, id: &str) {
    l.engine.opened();
    l.engine.submit(&format!("show-{id}"));
    l.wait(|e| matches!(e, Event::Page(p) if p.title == id).then_some(()));
}

/// Two pages that ask without a pause, each for something else. Both go on, at a pace that costs the launcher little.
#[test]
fn many_calls_cost_the_launcher_little() {
    let l = Launcher::new(folder(), Http::default());
    for (id, call) in [("asks", "store.get('x')"), ("draws", "page.card('g', { grid = big .. i })")] {
        install(&l, id, call);
        show(&l, id);
    }
    let start = Instant::now();
    // First they use what they have.
    while busy(&l, Duration::from_secs(1)).0 > 6.0 {
        assert!(start.elapsed() < Duration::from_secs(150), "{:?}", threads());
    }
    let n = |id: &str| l.text(&format!("n-{id}")).parse::<u64>().unwrap();
    let before = [n("asks"), n("draws")];
    let (share, _) = busy(&l, Duration::from_secs(5));
    assert!(share < 6.0, "{share} % of a core");
    let after = [n("asks"), n("draws")];
    assert!(before[0] < after[0] && before[1] < after[1], "{before:?} {after:?}");
    // One that waits for its answer is stopped at once.
    let start = Instant::now();
    l.text("plugin disable asks");
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
}

#[test]
#[ignore = "a measurement"]
fn measure() {
    let seconds: u64 = std::env::var("SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(6);
    let first: u64 = std::env::var("FIRST").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let only = std::env::var("ONLY").unwrap_or_default();
    let calls = [
        ("nothing", ""),
        ("give", "give('a', i)"),
        ("give-same", "give('a', 1)"),
        ("store.get", "store.get('x')"),
        ("store.set", "store.set('x', i)"),
        ("time.now", "time.now()"),
        ("time.format", "time.format()"),
        ("battery", "device.battery()"),
        ("status", "status('n ' .. i)"),
        ("log", "log('x')"),
        ("card", "page.card('g', { grid = 'n ' .. i })"),
        ("big-card", "page.card('g', { grid = big })"),
        ("open", "page.open(p)"),
        ("json", "store.set('x', big)"),
        ("db", "db.exec('insert into t values (1)')"),
        ("wrong", "pcall(files.read, '/x')"),
        ("notify", "pcall(notify, 'x', 'y')"),
        ("schedule", "schedule.at(time.now() + 90000 + i, { name = 'x' })"),
    ];
    for (name, call) in calls.iter().filter(|c| only.is_empty() || only.split(',').any(|o| o == c.0)) {
        let l = Launcher::new(folder(), Http::default());
        install(&l, "loop", call);
        show(&l, "loop");
        busy(&l, Duration::from_secs(first));
        let t0 = threads();
        let (share, seen) = busy(&l, Duration::from_secs(seconds));
        let t1 = threads();
        let mut top: Vec<_> = t1.iter().map(|(n, v)| (v - t0.get(n).copied().unwrap_or(0), n.clone())).filter(|t| t.0 > 10).collect();
        top.sort_by(|a, b| b.cmp(a));
        println!("{name:12} {share:5.1} % of a core, {seen} events, n {}  {top:?}", l.text("n-loop"));
        l.text("plugin disable loop");
    }
}
