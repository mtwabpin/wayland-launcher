//! The measurements. Every run is a new process. Variants take turns, so that a busy moment hits all of them.
use crate::{LANGS, sibling};
use std::sync::Barrier;
use worker_spike::host::{Launch, Policy, Report, Times, Worker};
use worker_spike::layer::{NET, PID, ROOT, USER};
use worker_spike::now_ns;

struct Series(Vec<f64>);

impl Series {
    fn at(&self, q: f64) -> f64 {
        let mut v = self.0.clone();
        v.sort_by(f64::total_cmp);
        v[((v.len() - 1) as f64 * q).round() as usize]
    }
    fn row(&self, name: &str) {
        println!("  {name:44}{:>9.2}{:>9.2}{:>9.2}", self.at(0.5), self.at(0.95), self.at(1.0));
    }
}

fn head(title: &str, n: usize) {
    println!("\n{title}\n  {:44}{:>9}{:>9}{:>9}", format!("ms, {n} runs"), "median", "p95", "worst");
}

fn ms(from: u64, to: u64) -> f64 {
    to.saturating_sub(from) as f64 / 1e6
}

fn trivial(lang: &str) -> &'static [u8] {
    if lang == "js" { b"1 + 1" } else { b"return 1 + 1" }
}

fn once(l: &Launch, script: &[u8], p: &Policy) -> Report {
    Worker::spawn(l, p).expect("spawn").run(script, p)
}

/// The steps of one run, in order. The first five end before the worker's own code matters.
const STEPS: &[(&str, fn(&Times) -> f64)] = &[
    ("clone, with the namespaces", |t| ms(t.spawn, t.child)),
    ("exec", |t| ms(t.child, t.execed)),
    ("load the program, to main()", |t| ms(t.execed, t.steps[0])),
    ("checks", |t| ms(t.steps[0], t.steps[1])),
    ("empty root", |t| ms(t.steps[1], t.steps[2])),
    ("capabilities and limits", |t| ms(t.steps[2], t.steps[3])),
    ("Landlock", |t| ms(t.steps[3], t.steps[4])),
    ("seccomp", |t| ms(t.steps[4], t.steps[5])),
    ("create the engine", |t| ms(t.steps[5], t.steps[6])),
    ("tell the host", |t| ms(t.steps[6], t.ready)),
    ("script: send, run, answer", |t| ms(t.sent, t.result)),
    ("clean up the dead worker", |t| ms(t.result, t.reaped)),
    ("SPAWN TO READY", |t| ms(t.spawn, t.ready)),
    ("SPAWN TO FIRST RESULT", |t| ms(t.spawn, t.result)),
];

fn load() -> String {
    std::fs::read_to_string("/proc/loadavg").unwrap().trim().to_string()
}

pub fn all(n: usize) {
    println!("load average before: {}", load());
    sizes();
    steps(n);
    namespaces(n);
    memory();
    at_once(n / 4);
    big_launcher(n / 2);
    limits(20);
    println!("\nload average after: {}", load());
}

fn sizes() {
    println!("\nBinary size");
    for (name, what) in [("worker", "static"), ("worker-dynamic", "dynamic, without glibc")] {
        let size = std::fs::metadata(sibling(name)).map(|m| m.len()).unwrap_or(0);
        println!("  {:44}{:>9.2} MiB", format!("{name} ({what})"), size as f64 / 1048576.0);
    }
}

fn steps(n: usize) {
    let p = Policy::default();
    for lang in LANGS {
        let off = Launch { hostile: true, layers: 0, ..Launch::new(&sibling("worker-hostile"), lang) };
        let variants = [
            ("sandbox on, static binary", Launch::new(&sibling("worker"), lang)),
            ("sandbox OFF, static binary", off),
            ("sandbox on, dynamic binary", Launch::new(&sibling("worker-dynamic"), lang)),
        ];
        let mut runs: Vec<Vec<Report>> = variants.iter().map(|_| Vec::new()).collect();
        for _ in 0..n {
            for (v, out) in variants.iter().zip(&mut runs) {
                let r = once(&v.1, trivial(lang), &p);
                assert_eq!(r.text, "2");
                out.push(r);
            }
        }
        for ((name, _), runs) in variants.iter().zip(&runs) {
            head(&format!("{lang}, {name}"), n);
            for (step, f) in STEPS {
                Series(runs.iter().map(|r| f(&r.times)).collect()).row(step);
            }
            Series(runs.iter().map(|r| r.cpu as f64 / 1e6).collect()).row("processor time of the worker");
        }
    }
}

fn namespaces(n: usize) {
    let p = Policy::default();
    let sets = [
        ("no namespace", 0),
        ("user", USER),
        ("user + network", USER | NET),
        ("user + process, IPC, host name, cgroup", USER | PID),
        ("user + mount", USER | ROOT),
        ("all", USER | NET | PID | ROOT),
    ];
    let mut out: Vec<(Vec<f64>, Vec<f64>)> = sets.iter().map(|_| Default::default()).collect();
    for _ in 0..n {
        for ((_, layers), (clone, reap)) in sets.iter().zip(&mut out) {
            let base = Launch::new(&sibling("worker-hostile"), "lua");
            let t = once(&Launch { hostile: true, layers: *layers, ..base }, b"return 2", &p).times;
            clone.push(ms(t.spawn, t.child));
            reap.push(ms(t.result, t.reaped));
        }
    }
    head("Cost of each namespace: clone()", n);
    out.iter().zip(&sets).for_each(|((c, _), (name, _))| Series(c.clone()).row(name));
    head("Cost of each namespace: kill and wait", n);
    out.iter().zip(&sets).for_each(|((_, r), (name, _))| Series(r.clone()).row(name));
}

/// Proportional, private and resident memory in KiB.
fn pss(pid: i32) -> [u64; 3] {
    let text = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).expect("smaps_rollup");
    let sum = |names: &[&str]| -> u64 {
        let lines = text.lines().filter(|l| names.iter().any(|n| l.starts_with(n)));
        lines.map(|l| l.split_whitespace().nth(1).unwrap().parse::<u64>().unwrap()).sum()
    };
    [sum(&["Pss:"]), sum(&["Private_Clean:", "Private_Dirty:"]), sum(&["Rss:"])]
}

fn memory() {
    println!("\nMemory of an idle worker, ready but without a script (KiB)");
    println!("  {:44}{:>9}{:>9}{:>9}", "", "PSS", "private", "RSS");
    let p = Policy::default();
    for lang in LANGS {
        for (binary, count) in [("worker", 1), ("worker", 10), ("worker-dynamic", 1)] {
            let spawn = |_| {
                let mut w = Worker::spawn(&Launch::new(&sibling(binary), lang), &p).unwrap();
                assert!(w.wait_ready().is_ok());
                w
            };
            let workers: Vec<Worker> = (0..count).map(spawn).collect();
            let sum = workers.iter().map(|w| pss(w.pid)).fold([0; 3], |a, b| {
                [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
            });
            let [a, b, c] = sum.map(|v| v / count as u64);
            println!("  {:44}{a:>9}{b:>9}{c:>9}", format!("{lang}, {binary}, each of {count}"));
        }
    }
}

fn at_once(n: usize) {
    let p = Policy::default();
    head("10 workers started at the same moment, until the last one is done", n);
    for lang in LANGS {
        let l = Launch::new(&sibling("worker"), lang);
        let (mut ready, mut result, mut first) = (vec![], vec![], vec![]);
        for _ in 0..n {
            let barrier = Barrier::new(10);
            let times: Vec<Times> = std::thread::scope(|s| {
                let run = || {
                    barrier.wait();
                    once(&l, trivial(lang), &p).times
                };
                let threads: Vec<_> = (0..10).map(|_| s.spawn(run)).collect();
                threads.into_iter().map(|t| t.join().unwrap()).collect()
            });
            let start = times.iter().map(|t| t.spawn).min().unwrap();
            first.push(ms(start, times.iter().map(|t| t.result).min().unwrap()));
            ready.push(ms(start, times.iter().map(|t| t.ready).max().unwrap()));
            result.push(ms(start, times.iter().map(|t| t.result).max().unwrap()));
        }
        Series(first).row(&format!("{lang}: first result"));
        Series(ready).row(&format!("{lang}: all ready"));
        Series(result).row(&format!("{lang}: all results"));
        // The same with workers that were started earlier.
        let mut warm = vec![];
        for _ in 0..n {
            let mut workers: Vec<Worker> = (0..10).map(|_| Worker::spawn(&l, &p).unwrap()).collect();
            workers.iter_mut().for_each(|w| assert!(w.wait_ready().is_ok()));
            let start = now_ns();
            let last = std::thread::scope(|s| {
                let threads: Vec<_> = workers
                    .into_iter()
                    .map(|w| s.spawn(|| w.run(trivial(lang), &p).times.result))
                    .collect();
                threads.into_iter().map(|t| t.join().unwrap()).max().unwrap()
            });
            warm.push(ms(start, last));
        }
        Series(warm).row(&format!("{lang}: all results, workers prestarted"));
    }
}

/// A launcher with a window uses far more memory than this tool. fork() would copy its page tables.
fn big_launcher(n: usize) {
    let p = Policy::default();
    let l = Launch::new(&sibling("worker"), "lua");
    let run = || Series((0..n).map(|_| once(&l, trivial("lua"), &p).times).map(|t| ms(t.spawn, t.result)).collect());
    let small = run();
    let ballast = vec![1u8; 400 << 20];
    let big = run();
    std::hint::black_box(&ballast);
    head("Spawn to first result, by the size of the launcher", n);
    small.row("this tool, a few MiB");
    big.row("the same with 400 MiB in use");
}

fn limits(n: usize) {
    let p = Policy { time_ms: 100, ..Policy::default() };
    head("Trouble: from the limit (or the script's start) to a cleaned-up worker", n);
    let cases: [(&str, [&str; 2], bool); 4] = [
        ("endless loop, after the time limit",
         ["while true do end", "while (true) {}"], true),
        ("endless loop in a C function, after the limit",
         ["string.find(string.rep('a', 200000), '.-.-.-.-b')",
          "'a'.repeat(4e6).indexOf('a'.repeat(2e6) + 'b')"], true),
        ("64 MiB used up by one big string, from start",
         ["local s = 'x' while true do s = s .. s end",
          "let s = 'x'; while (true) s = s.repeat(2)"], false),
        ("64 MiB used up by small objects, from start",
         ["local t = {} while true do t[#t + 1] = {} end",
          "const t = []; while (true) t.push({})"], false),
    ];
    for (name, scripts, after_limit) in cases {
        for (lang, script) in LANGS.iter().zip(scripts) {
            let p = if after_limit { &p } else { &Policy::default() };
            let l = Launch::new(&sibling("worker"), lang);
            let base = if after_limit { p.time_ms as f64 } else { 0.0 };
            let time = |t: Times| ms(t.sent, t.reaped) - base;
            Series((0..n).map(|_| time(once(&l, script.as_bytes(), p).times)).collect())
                .row(&format!("{lang}: {name}"));
        }
    }
    println!("  (the host waits {} ms longer than the limit before it kills)", p.grace_ms);
}
