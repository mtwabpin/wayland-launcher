//! worker-lab run <script.lua|script.js> [granted folder]   run one script in the real worker
//! worker-lab test                                          the hostile tests, with a pass/fail table
//! worker-lab bench [runs]                                  the measurements
mod attack;
mod bench;
mod plain;

use std::path::{Path, PathBuf};
use worker_spike::host::{Launch, Policy, Worker};

/// The worker binaries sit next to this one.
pub fn sibling(name: &str) -> PathBuf {
    std::env::current_exe().unwrap().with_file_name(name)
}

pub const LANGS: [&str; 2] = ["lua", "js"];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("run") if args.len() > 1 => run(&args[1], args.get(2)),
        Some("test") => {
            let mut failed = plain::all();
            failed += attack::all();
            println!("\n{}", if failed == 0 { "RESULT: all passed" } else { "RESULT: FAILED" });
            std::process::exit((failed > 0) as i32);
        }
        Some("bench") => bench::all(args.get(1).and_then(|n| n.parse().ok()).unwrap_or(200)),
        // Used by the tests.
        Some("victim") => attack::victim(&args[1], &args[2]),
        Some("orphan") => plain::orphan(),
        _ => {
            eprintln!("usage: worker-lab run <script> [folder] | test | bench [runs]");
            std::process::exit(2);
        }
    }
}

/// A plugin's text may hold terminal control sequences. Show them instead of obeying them.
fn plain_text(s: &str) -> String {
    let show = |c: char| c.is_control() && c != '\n' && c != '\t';
    s.chars().map(|c| if show(c) { c.escape_default().to_string() } else { c.into() }).collect()
}

fn run(script: &str, folder: Option<&String>) {
    let lang = if script.ends_with(".js") { "js" } else { "lua" };
    let source = std::fs::read(script).expect("script");
    let folder = folder.map(|f| Path::new(f).canonicalize().expect("folder"));
    let policy = Policy { folder, ..Policy::default() };
    let worker = Worker::spawn(&Launch::new(&sibling("worker"), lang), &policy).expect("worker");
    let r = worker.run(&source, &policy);
    r.logs.iter().for_each(|l| println!("{}", plain_text(l)));
    let ms = |ns: u64| ns as f64 / 1e6;
    println!("{:?}: {}", r.end, plain_text(&r.text));
    eprintln!(
        "ready after {:.2} ms, result after {:.2} ms, peak memory {} KiB, processor {:.2} ms",
        ms(r.times.ready.saturating_sub(r.times.spawn)),
        ms(r.times.result - r.times.spawn),
        r.peak_kib,
        ms(r.cpu),
    );
}
