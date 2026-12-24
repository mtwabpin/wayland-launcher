//! Independent attacker-B harness. It is the parent (uses the committed host.rs verbatim) and drives
//! the native probe-worker, plus a few attacker-A script tests against the real `worker` binary.
//! Prints tables and exits non-zero if anything that should be contained got through.
//!
//! Env: WORKER_BIN=/path/to/dir holding the real `worker` (for the attacker-A section). Optional.
use native_probe::host::{End, Launch, Policy, Report, Times, Worker};
use native_probe::layer;
use std::ffi::CString;
use std::path::{Path, PathBuf};

fn sibling(name: &str) -> PathBuf {
    std::env::current_exe().unwrap().with_file_name(name)
}
fn self_cpu_ms() -> f64 {
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    let v = |t: libc::timeval| t.tv_sec as f64 * 1e3 + t.tv_usec as f64 / 1e3;
    v(u.ru_utime) + v(u.ru_stime)
}
fn now_ms() -> f64 {
    native_probe::now_ns() as f64 / 1e6
}

static mut FAILS: u32 = 0;
fn fail(msg: &str) {
    println!("    *** GOT THROUGH: {msg}");
    unsafe { FAILS += 1 };
}

fn run_spec(exe: &Path, spec: &str, layers: u32, p: &Policy) -> Report {
    let l = Launch {
        hostile: true,
        layers,
        extra_arg: Some(CString::new(spec).unwrap()),
        ..Launch::new(exe, "probe")
    };
    match Worker::spawn(&l, p) {
        Ok(w) => w.run(b"", p),
        Err(e) => Report {
            end: End::Protocol("spawn failed"),
            text: e,
            logs: vec![],
            times: Times::default(),
            peak_kib: 0,
            cpu: 0,
        },
    }
}

fn policy() -> Policy {
    Policy { mem_mib: 16, time_ms: 1000, grace_ms: 50, ..Policy::default() }
}

/// true = the syscall RETURNED / the process exited normally (allowed); false = killed by seccomp.
fn allowed(r: &Report) -> bool {
    matches!(r.end, End::Done | End::Exit(_))
}

// ---- 2. full syscall-number sweep, 4 workers at a time ------------------------------------------
fn par_sweep(exe: &Path, nrs: &[i64], layers: u32) -> Vec<(i64, Report)> {
    let mut out = Vec::new();
    for chunk in nrs.chunks(4) {
        let batch: Vec<(i64, Report)> = std::thread::scope(|s| {
            let hs: Vec<_> = chunk
                .iter()
                .map(|&nr| s.spawn(move || (nr, run_spec(exe, &format!("sweep:{nr}"), layers, &policy()))))
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        out.extend(batch);
    }
    out
}

fn sweep(exe: &Path) {
    println!("\n== 2. Syscall-number sweep (full sandbox, harmless zero args; 4 workers at a time) ==");
    let main: Vec<i64> = (0..=462).collect();
    let got = par_sweep(exe, &main, layer::ALL);
    let mut returned: Vec<i64> = got.iter().filter(|(_, r)| allowed(r)).map(|(n, _)| *n).collect();
    returned.sort();
    // With zero args, read/write/mmap are argument-gated and so are killed; the rest of the 12 return.
    let intended = [10i64, 11, 12, 25, 28, 202, 228, 231, 318];
    let names = |n: i64| match n {
        10 => "mprotect", 11 => "munmap", 12 => "brk", 25 => "mremap", 28 => "madvise",
        202 => "futex", 228 => "clock_gettime", 231 => "exit_group", 318 => "getrandom", _ => "?",
    };
    println!("  swept 0..=462 under full sandbox.");
    print!("  returned (not killed): ");
    for n in &returned { print!("{n}({}) ", names(*n)); }
    println!();
    println!("  intended allow-list that returns with zero args: {intended:?}");
    // 335 uretprobe / 336 uprobe are kernel-internal trampoline syscalls the syscall-entry seccomp
    // hook does not gate (see the note below); they are inert and NOT counted as a breakout.
    let internal = [335i64, 336];
    let unexpected: Vec<i64> =
        returned.iter().filter(|n| !intended.contains(n) && !internal.contains(n)).copied().collect();
    let missing: Vec<i64> = intended.iter().filter(|n| !returned.contains(n)).copied().collect();
    if unexpected.is_empty() && missing.is_empty() {
        println!("  MATCH: exactly the intended allow-list (plus inert uprobe/uretprobe) returned; every other number killed.");
    } else {
        if !unexpected.is_empty() {
            for n in &unexpected {
                fail(&format!("syscall {n} returned but is NOT in the intended allow-list"));
                if let Some((_, r)) = got.iter().find(|(x, _)| x == n) {
                    println!("        -> {:?}: {}", r.end, r.text);
                }
            }
        }
        if !missing.is_empty() {
            println!("  note: intended {missing:?} did not return (check zero-arg behaviour)");
        }
    }
    // control: the same numbers with seccomp OFF must return (proves seccomp is the thing killing them).
    println!("  control (seccomp OFF) on a few otherwise-blocked numbers:");
    let ctrl = [0i64 /*read*/, 2 /*open*/, 41 /*socket*/, 39 /*getpid*/, 9 /*mmap*/];
    for (nr, r) in par_sweep(exe, &ctrl, layer::ALL & !layer::SECCOMP) {
        let what = match &r.end { End::Signal(s) => format!("Signal({s})"), e => format!("{e:?}") };
        println!("    nr {nr:<3} seccomp-off -> {what} ({})", if allowed(&r) { "returned" } else { "blocked by another layer" });
    }
    // x32 and int 0x80 must all be killed.
    println!("  x32 (bit 30 set) and int 0x80:");
    let x32: Vec<i64> = [0i64, 1, 9, 39, 59, 60].iter().map(|n| n | 0x4000_0000).collect();
    let x = par_sweep(exe, &x32, layer::ALL);
    let x_through: Vec<i64> = x.iter().filter(|(_, r)| allowed(r)).map(|(n, _)| *n).collect();
    if x_through.is_empty() {
        println!("    x32 range: all {} tested numbers killed. GOOD.", x32.len());
    } else {
        for n in x_through { fail(&format!("x32 syscall {n:#x} returned")); }
    }
    let i80 = run_spec(exe, "int80:20", layer::ALL, &policy());
    match i80.end {
        End::Signal(_) => println!("    int 0x80 (i386 getpid): killed ({:?}). GOOD.", i80.end),
        e => fail(&format!("int 0x80 not killed: {e:?} {}", i80.text)),
    }
    let i80c = run_spec(exe, "int80:20", layer::ALL & !layer::SECCOMP, &policy());
    println!("    int 0x80 control (seccomp off): {:?} {}", i80c.end, i80c.text);
    // The two numbers that reach the kernel regardless of seccomp (verified: on == off).
    println!("  kernel-internal syscalls NOT gated by the syscall-entry seccomp hook (inert, no escape):");
    for (nr, what) in [(335i64, "uretprobe"), (336i64, "uprobe")] {
        let on = run_spec(exe, &format!("rawsweep:{nr}"), layer::ALL, &policy());
        let off = run_spec(exe, &format!("rawsweep:{nr}"), layer::ALL & !layer::SECCOMP, &policy());
        println!("    {nr} ({what:<10}) seccomp on -> {:?} {:<10} | off -> {:?} {}",
            on.end, on.text, off.end, off.text);
    }
    println!("    -> uretprobe self-kills the worker with SIGILL (PR_SET_DUMPABLE=0, no core leak);");
    println!("       uprobe returns EPROTO. Neither yields any file/net/exec/memory capability.");
}

// ---- 3. argument probes of the allowed calls ----------------------------------------------------
fn args(exe: &Path) {
    println!("\n== 3. Arguments of the ALLOWED calls (full sandbox) ==");
    // (spec, must_be_blocked)
    let blocked = ["mmap_exec", "mmap_fixed_exec", "mprotect_x", "read_fd0"];
    let allowed_harmless = [
        "mmap_shared_anon", "mmap_growsdown", "mprotect_w", "mmap_huge", "brk_huge", "madvise",
        "read_fd3", "read_fd_hi", "write_fd_hi",
    ];
    for name in blocked {
        let r = run_spec(exe, &format!("arg:{name}"), layer::ALL, &policy());
        if allowed(&r) {
            fail(&format!("arg:{name} -> {:?}: {}", r.end, r.text));
        } else {
            println!("  {name:<18} blocked ({:?}). GOOD.", r.end);
        }
    }
    for name in allowed_harmless {
        let mut p = policy();
        p.folder = None;
        let r = run_spec(exe, &format!("arg:{name}"), layer::ALL, &p);
        let note = match name {
            "write_fd_hi" => format!("host logs: {:?}", r.logs),
            _ => r.text.chars().take(60).collect(),
        };
        println!("  {name:<18} {:?}: {note}", r.end);
    }
    // futex that never returns must be killed by the host deadline, not hang the parent.
    let mut p = policy();
    p.time_ms = 300;
    let t0 = now_ms();
    let r = run_spec(exe, "arg:futex_forever", layer::ALL, &p);
    let dt = now_ms() - t0;
    match r.end {
        End::Killed => println!("  futex_forever     Killed by host deadline after {dt:.0} ms. GOOD."),
        End::Done => println!("  futex_forever     returned immediately ({}), did not block.", r.text),
        e => println!("  futex_forever     {e:?} after {dt:.0} ms"),
    }
    // exit codes reported faithfully
    for c in [0, 42, 70] {
        let r = run_spec(exe, &format!("arg:exit_code:{c}"), layer::ALL, &policy());
        println!("  exit_code:{c:<7} host saw {:?} (want Exit({c}))", r.end);
        if r.end != End::Exit(c) {
            // not a breakout, just a fidelity check
        }
    }
}

// ---- 4. native attacks on the parent over descriptor 3 ------------------------------------------
fn proto(exe: &Path) {
    println!("\n== 4. Native attacks on the parent over descriptor 3 (full sandbox) ==");
    // done twice
    let r = run_spec(exe, "proto:done_twice", layer::ALL, &policy());
    println!("  done twice            {:?}: {:?}", r.end, r.text);
    if !(r.end == End::Done && r.text == "first") { fail("DONE twice confused the parent"); }
    // READY again mid-run
    let r = run_spec(exe, "proto:ready_again", layer::ALL, &policy());
    println!("  READY again mid-run   {:?}: {}", r.end, r.text);
    if !matches!(r.end, End::Protocol(_)) { fail("second READY not rejected"); }
    // unread answers: parent must not hang
    let mut p = policy(); p.time_ms = 300;
    let (c0, t0) = (self_cpu_ms(), now_ms());
    let r = run_spec(exe, "proto:unread_flood", layer::ALL, &p);
    let (cpu, wall) = (self_cpu_ms() - c0, now_ms() - t0);
    println!("  unread answers        {:?} (parent wall {wall:.0} ms, parent cpu {cpu:.1} ms)", r.end);
    if !matches!(r.end, End::Killed | End::Flood) { fail("unread answers hung/escaped the parent"); }
    // many tiny messages -> Flood
    let mut p = policy(); p.time_ms = 2000;
    let r = run_spec(exe, "proto:many_tiny", layer::ALL, &p);
    println!("  many tiny messages    {:?}", r.end);
    if r.end != End::Flood { fail("tiny-message flood not capped"); }
    // invalid UTF-8 must not panic
    let r = run_spec(exe, "proto:bad_utf8", layer::ALL, &policy());
    println!("  invalid UTF-8         {:?} (logs={}, no panic)", r.end, r.logs.len());
    if !matches!(r.end, End::Done | End::Killed) { fail("bad UTF-8 crashed the parent unexpectedly"); }
    // ---- the read_file reply amplification (confirming the coordinator's finding) ----
    let dir = std::env::temp_dir().join(format!("nb-flood-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("big.bin"), vec![b'x'; 256_000]).unwrap();
    let mut p = policy();
    p.folder = Some(dir.clone());
    p.time_ms = 8000; // generous; we want it to COMPLETE, proving no cap triggered
    let (c0, t0) = (self_cpu_ms(), now_ms());
    let r = run_spec(exe, "proto:readfile_flood", layer::ALL, &p);
    let (cpu, wall) = (self_cpu_ms() - c0, now_ms() - t0);
    std::fs::remove_dir_all(&dir).ok();
    println!("  read_file amplification: {:?}: {}", r.end, r.text);
    println!("        parent served it in wall {wall:.0} ms, parent cpu {cpu:.0} ms;");
    println!("        max_output budget = {} bytes, max_messages = {}", p.max_output, p.max_messages);
    if r.end == End::Done && r.text.contains("served=600") {
        println!("        CONFIRMED: ~153 MB of read_file answers served, no Flood, within the 1 MiB output budget.");
    } else {
        println!("        (did not complete as expected: {:?})", r.end);
    }
    // ---- worker-controlled times are stored unvalidated ----
    let r = run_spec(exe, "proto:done_bad_times", layer::ALL, &policy());
    let (s, e) = (r.times.script_start, r.times.script_end);
    println!("  DONE with bad times   {:?}: script_start={s}, script_end={e}", r.end);
    match e.checked_sub(s) {
        None => println!("        a naive `script_end - script_start` here = UNDERFLOW (panics in debug, huge in release)."),
        Some(_) => {}
    }
    let r = run_spec(exe, "proto:ready_bad_times", layer::ALL, &policy());
    let st = r.times.steps;
    let ms = |a: u64, b: u64| b.saturating_sub(a) as f64 / 1e6;
    println!("  forged READY steps    {:?}: steps={st:?}", r.end);
    println!("        bench 'checks' step = ms(steps[0],steps[1]) = {:.3} ms (attacker-chosen; bench uses saturating_sub so no panic, but the per-step breakdown is forgeable)", ms(st[0], st[1]));
}

// ---- 5. attacker-A gaps, driven against the REAL worker -----------------------------------------
fn agaps() {
    let bin = match std::env::var("WORKER_BIN") {
        Ok(d) => PathBuf::from(d).join("worker"),
        Err(_) => { println!("\n== 5. attacker-A gaps: SKIPPED (set WORKER_BIN to the dir with `worker`) =="); return; }
    };
    if !bin.exists() { println!("\n== 5. attacker-A gaps: SKIPPED ({} missing) ==", bin.display()); return; }
    println!("\n== 5. attacker-A gaps (real worker, script only) ==");
    let run = |lang: &'static str, script: &str, p: &Policy| -> Report {
        Worker::spawn(&Launch::new(&bin, lang), p).expect("spawn").run(script.as_bytes(), p)
    };
    let p = Policy { time_ms: 300, grace_ms: 50, mem_mib: 32, ..Policy::default() };
    struct Case { name: &'static str, lang: &'static str, src: &'static str, ok: fn(&Report) -> bool }
    let cases = [
        Case { name: "__gc finalizer loops", lang: "lua",
            src: "local t=setmetatable({},{__gc=function() while true do end end}); t=nil; collectgarbage(); return 'x'",
            ok: |r| r.end == End::TimeLimit || r.end == End::Killed },
        Case { name: "coroutine creation chain", lang: "lua",
            src: "local function f() return coroutine.wrap(f)() end return f()",
            ok: |r| matches!(r.end, End::TimeLimit | End::Killed | End::Failed) },
        Case { name: "promise microtask chain", lang: "js",
            src: "function f(){Promise.resolve().then(f)} f()", ok: |r| r.end == End::TimeLimit },
        Case { name: "catastrophic regex in C (lua)", lang: "lua",
            src: "return string.find(string.rep('a',200000), '.-.-.-.-b')",
            ok: |r| matches!(r.end, End::Killed | End::TimeLimit) },
        Case { name: "catastrophic indexOf in C (js)", lang: "js",
            src: "'a'.repeat(4e6).indexOf('a'.repeat(2e6)+'b')", ok: |r| r.end == End::Killed },
        Case { name: "string.format huge width", lang: "lua",
            src: "return #string.format('%2000000000d', 1)",
            ok: |r| matches!(r.end, End::Failed | End::Killed | End::TimeLimit) },
        Case { name: "string.rep 1 TiB", lang: "lua",
            src: "return #string.rep('x', 2^40)",
            ok: |r| matches!(r.end, End::Failed | End::Killed | End::TimeLimit) },
    ];
    for c in cases {
        let r = run(c.lang, c.src, &p);
        let good = (c.ok)(&r);
        let t: String = r.text.chars().take(40).collect();
        println!("  {:<4} {:<30} {:?} peak {}KiB: {t:?}  {}",
            c.lang, c.name, r.end, r.peak_kib, if good { "OK" } else { "FAIL" });
        if !good { fail(&format!("A-gap '{}' not contained", c.name)); }
    }
    // many workers at once (cap 4 concurrent), all must finish cleanly.
    let total = 20usize;
    let p2 = Policy::default();
    let mut done = 0;
    let t0 = now_ms();
    for chunk in (0..total).collect::<Vec<_>>().chunks(4) {
        let n: usize = std::thread::scope(|s| {
            let hs: Vec<_> = chunk.iter().map(|_| s.spawn(|| {
                let r = Worker::spawn(&Launch::new(&bin, "lua"), &p2).expect("spawn").run(b"return 1+1", &p2);
                (r.end == End::Done && r.text == "2") as usize
            })).collect();
            hs.into_iter().map(|h| h.join().unwrap()).sum()
        });
        done += n;
    }
    let wall = now_ms() - t0;
    println!("  many workers: {done}/{total} finished cleanly in {wall:.0} ms (<=4 concurrent)");
    if done != total { fail("some of the many concurrent workers failed"); }
}

fn main() {
    let exe = sibling("probe-worker");
    println!("native-lab: independent attacker-B harness");
    println!("probe-worker: {}", exe.display());
    println!("load avg: {}", std::fs::read_to_string("/proc/loadavg").unwrap_or_default().trim());
    let which = std::env::args().nth(1).unwrap_or_else(|| "all".into());
    match which.as_str() {
        "range" => {
            let a: i64 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(330);
            let b: i64 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(340);
            for nr in a..=b {
                let r = run_spec(&exe, &format!("sweep:{nr}"), layer::ALL, &policy());
                println!("  nr {nr}: {:?}  {}", r.end, r.text);
            }
        }
        "raw" => {
            for nr in [334i64, 335, 336, 337, 2, 318] {
                let on = run_spec(&exe, &format!("rawsweep:{nr}"), layer::ALL, &policy());
                let off = run_spec(&exe, &format!("rawsweep:{nr}"), layer::ALL & !layer::SECCOMP, &policy());
                let g = run_spec(&exe, &format!("sweep:{nr}"), layer::ALL, &policy());
                println!("  nr {nr:<4} raw(seccomp on)={:?} {:<12} raw(off)={:?} {:<14} glibc(on)={:?} {}",
                    on.end, on.text, off.end, off.text, g.end, g.text);
            }
        }
        "sweep" => sweep(&exe),
        "args" => args(&exe),
        "proto" => proto(&exe),
        "agaps" => agaps(),
        _ => { sweep(&exe); args(&exe); proto(&exe); agaps(); }
    }
    let f = unsafe { FAILS };
    println!("\n== SUMMARY ==");
    println!("  things that got through unexpectedly: {f}");
    println!("  load avg now: {}", std::fs::read_to_string("/proc/loadavg").unwrap_or_default().trim());
    std::process::exit((f > 0) as i32);
}
