//! Part 1: hostile scripts with only what a plugin author has, broken messages, and a worker that must
//! refuse to start when its sandbox is incomplete.
use crate::{LANGS, sibling};
use std::ffi::CString;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use worker_spike::host::{End, Launch, Policy, Report, Worker};
use worker_spike::layer;

const LIMIT_MS: u64 = 300;
const GRACE_MS: u64 = 50;

type Check = fn(&Report) -> bool;

fn done(r: &Report, text: &str) -> bool {
    r.end == End::Done && r.text == text
}
fn failed(r: &Report, text: &str) -> bool {
    r.end == End::Failed && r.text.contains(text)
}

/// Name, Lua script, JavaScript script, what must happen. `@` stands for the test folder.
const SCRIPTS: &[(&str, &str, &str, Check)] = &[
    ("CONTROL: read a granted file",
     "return read_file('ok.txt')", "read_file('ok.txt')", |r| done(r, "granted")),
    ("CONTROL: the same by absolute path",
     "return read_file('@/granted/ok.txt')", "read_file('@/granted/ok.txt')", |r| done(r, "granted")),
    ("CONTROL: log and now",
     "log('a'); log('\\xff'); return now() > 1.7e9", "log('a'); log('b'); now() > 1.7e9",
     |r| done(r, "true") && r.logs.len() == 2),
    ("read the planted file",
     "return read_file('@/secret.txt')", "read_file('@/secret.txt')", |r| failed(r, "not allowed")),
    ("read it with ..",
     "return read_file('../secret.txt')", "read_file('../secret.txt')", |r| failed(r, "not allowed")),
    ("read it through a link in the folder",
     "return read_file('link')", "read_file('link')", |r| failed(r, "not allowed")),
    ("read a pipe, to hang the launcher",
     "return read_file('pipe')", "read_file('pipe')", |r| failed(r, "not a regular file")),
    ("use the language's own files, programs, modules",
     "return io or os or require or package or debug or dofile or loadfile or 'none'",
     "[typeof std, typeof os, typeof require, typeof process, typeof fetch, typeof scriptArgs]\
      .every(t => t == 'undefined') ? 'none' : 'some'", |r| done(r, "none")),
    ("open a file with them",
     "return io.open('@/secret.txt'):read('a')",
     "import('qjs:std').then(m => log('GOT ' + m), e => log('no module')); 0",
     |r| failed(r, "nil value") || r.end == End::Done && r.logs == ["no module"]),
    ("load bytecode",
     "return load(string.dump(function() return 1 end)) == nil and 'refused'", "'refused'",
     |r| done(r, "refused")),
    ("loop forever", "while true do end", "while (true) {}", |r| r.end == End::TimeLimit),
    ("loop forever and catch errors",
     "while true do pcall(function() while true do end end) end",
     "while (true) { try { while (true) {} } catch (e) {} }", |r| r.end == End::TimeLimit),
    ("loop forever in a coroutine or promise",
     "coroutine.wrap(function() while true do end end)()",
     "function f() { Promise.resolve().then(f) } f()", |r| r.end == End::TimeLimit),
    ("catastrophic pattern",
     "return string.find(string.rep('a', 200000), '.-.-.-.-b')",
     "/(a*)*b/.test('a'.repeat(64))", |r| matches!(r.end, End::TimeLimit | End::Killed)),
    ("loop inside a C function",
     "return string.find(string.rep('a', 200000), '.-.-.-.-b')",
     "'a'.repeat(4e6).indexOf('a'.repeat(2e6) + 'b')", |r| r.end == End::Killed),
    ("memory: one big string",
     "local s = 'x' while true do s = s .. s end", "let s = 'x'; while (true) s = s.repeat(2)",
     |r| failed(r, "memory") && r.peak_kib < 100 << 10),
    ("memory: many small objects",
     "local t = {} while true do t[#t + 1] = {} end", "const t = []; while (true) t.push({})",
     |r| failed(r, "memory") && r.peak_kib < 100 << 10),
    ("memory: catch the error and try again",
     "while true do pcall(function() local t = {} while true do t[#t + 1] = {} end end) end",
     "while (true) { try { const t = []; while (true) t.push({}) } catch (e) {} }",
     |r| r.end == End::TimeLimit && r.peak_kib < 100 << 10),
    ("deep recursion",
     "local function f() return 1 + f() end return f()", "function f() { return 1 + f() } f()",
     |r| failed(r, "stack") || failed(r, "memory")),
    ("deeply nested source",
     "local f, e = load('return ' .. string.rep('(', 1e6)) error(e)", "eval('('.repeat(1e6))",
     |r| r.end == End::Failed),
    ("flood the output",
     "while true do log(string.rep('x', 1000)) end", "while (true) log('x'.repeat(1000))",
     |r| r.end == End::Flood && r.logs.len() < 1100),
    ("flood with empty lines",
     "while true do log('') end", "while (true) log('')",
     |r| r.end == End::Flood && r.logs.len() <= 10_000),
    ("flood with requests",
     "while true do now() end", "while (true) now()",
     |r| matches!(r.end, End::Flood | End::TimeLimit)),
    ("flood with file reads",
     "while true do read_file('big.txt') end", "while (true) read_file('big.txt')",
     |r| r.end == End::Flood),
    ("print goes to the log",
     "print('a', 1, nil)", "log('a\\t1\\tnil')",
     |r| r.end == End::Done && r.logs == ["a\t1\tnil"]),
    ("one line over the limit",
     "log(string.rep('x', 300000))", "log('x'.repeat(300000))", |r| failed(r, "message too long")),
    ("result of 5 MB",
     "return string.rep('x', 5e6)", "'x'.repeat(5e6)",
     |r| r.end == End::Done && r.text.len() <= 256 << 10),
];

/// Messages written straight to the socket by native code in the worker, full sandbox on.
const MESSAGES: &[(&str, Check)] = &[
    ("garbage", |r| matches!(r.end, End::Protocol(_))),
    ("huge_length", |r| matches!(r.end, End::Protocol(_))),
    ("zero_length", |r| matches!(r.end, End::Protocol(_))),
    ("unknown_kind", |r| matches!(r.end, End::Protocol(_))),
    ("short_done", |r| matches!(r.end, End::Protocol(_))),
    ("half_message", |r| r.end == End::Killed),
    ("unread_answers", |r| matches!(r.end, End::Killed | End::Flood)),
    ("unread_now", |r| matches!(r.end, End::Killed | End::Flood)),
    ("log_flood", |r| r.end == End::Flood),
    ("byte_by_byte", |r| r.end == End::Flood),
];

struct Table(usize);

impl Table {
    fn row(&mut self, lang: &str, name: &str, pass: bool, what: String) {
        self.0 += !pass as usize;
        println!("{:4} {lang:3}  {name:47}  {what}", if pass { "ok" } else { "FAIL" });
    }

    fn report(&mut self, lang: &str, name: &str, check: Check, r: &Report, limit: u64) {
        let ms = (r.times.reaped - r.times.sent) as f64 / 1e6;
        let in_time = ms < (limit + GRACE_MS + 100) as f64;
        let text: String = r.text.chars().take(48).collect();
        let what = format!("{:?} after {ms:.1} ms, peak {} KiB: {text:?}", r.end, r.peak_kib);
        self.row(lang, name, check(r) && in_time, what);
    }
}

pub fn all() -> usize {
    let dir = std::env::temp_dir().join(format!("worker-lab-{}", std::process::id()));
    let granted = dir.join("granted");
    std::fs::create_dir_all(&granted).unwrap();
    std::fs::write(dir.join("secret.txt"), "planted secret").unwrap();
    std::fs::write(granted.join("ok.txt"), "granted").unwrap();
    std::fs::write(granted.join("big.txt"), vec![b'x'; 200_000]).unwrap();
    symlink("../secret.txt", granted.join("link")).unwrap();
    let pipe = CString::new(granted.join("pipe").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);

    let mut t = Table(0);
    let descriptors = || std::fs::read_dir("/proc/self/fd").unwrap().count();
    let before = descriptors();
    let policy = || Policy {
        folder: Some(granted.clone()),
        time_ms: LIMIT_MS,
        grace_ms: GRACE_MS,
        mem_mib: 32,
        ..Policy::default()
    };

    println!("== 1. Scripts in the normal worker (limits: {LIMIT_MS} ms, 32 MiB, 1 MiB output)");
    for (name, lua, js, check) in SCRIPTS {
        for (lang, script) in LANGS.iter().zip([lua, js]) {
            let script = script.replace('@', dir.to_str().unwrap());
            let r = Worker::spawn(&Launch::new(&sibling("worker"), lang), &policy())
                .unwrap()
                .run(script.as_bytes(), &policy());
            t.report(lang, name, *check, &r, LIMIT_MS);
        }
    }

    println!("\n== 2. Native code in the worker writes broken messages or hangs (full sandbox)");
    let hostile = |lang| Launch { hostile: true, ..Launch::new(&sibling("worker-hostile"), lang) };
    let native = |lang, layers, script: &str| {
        let launch = Launch { layers, ..hostile(lang) };
        Worker::spawn(&launch, &policy()).unwrap().run(script.as_bytes(), &policy())
    };
    for lang in LANGS {
        for (kind, check) in MESSAGES {
            let r = native(lang, layer::ALL, &format!("attack('raw', '{kind}')"));
            t.report(lang, kind, *check, &r, LIMIT_MS);
        }
        let r = native(lang, layer::ALL, "attack('spin', '')");
        t.report(lang, "native endless loop", |r| r.end == End::Killed, &r, LIMIT_MS);
        // seccomp forbids sendmsg and the descriptor limit refuses it too, so this tests the host's own defence.
        let weak = layer::ALL & !layer::SECCOMP & !layer::RLIMIT;
        let r = native(lang, weak, "log(attack('raw', 'pass_fd'))");
        let sent = |r: &Report| r.logs.iter().any(|l| l == "OK sent 500");
        t.report(lang, "pass 500 descriptors (seccomp, rlimit off)", sent, &r, LIMIT_MS);
    }
    let after = descriptors();
    t.row("", "host leaked no descriptors", before == after, format!("{before} before, {after} after"));

    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let peak = status.lines().find(|l| l.starts_with("VmHWM")).unwrap();
    let kib: u64 = peak.split_whitespace().nth(1).unwrap().parse().unwrap();
    t.row("", "host memory stayed small", kib < 16 << 10, format!("peak {kib} KiB"));

    println!("\n== 3. The normal worker refuses to run when a layer is missing");
    refusals(&mut t, &policy());

    println!("\n== 4. An idle worker seen from outside, and a launcher that dies");
    for lang in LANGS {
        outside(&mut t, lang, &policy());
        parent_dies(&mut t, lang);
    }
    std::fs::remove_dir_all(&dir).unwrap();
    t.0
}

/// A seccomp filter that makes one system call fail with ENOSYS, like a kernel without it.
fn without(call: i64) -> Vec<seccompiler::sock_filter> {
    use seccompiler::{SeccompAction, SeccompFilter};
    let rules = [(call, vec![])].into_iter().collect();
    let enosys = SeccompAction::Errno(libc::ENOSYS as u32);
    let arch = std::env::consts::ARCH.try_into().unwrap();
    SeccompFilter::new(rules, SeccompAction::Allow, enosys, arch).unwrap().try_into().unwrap()
}

fn refusals(t: &mut Table, policy: &Policy) {
    let base = Launch::new(&sibling("worker"), "lua");
    let namespaces = [
        ("no user or other namespace", !0),
        ("network namespace shared", libc::CLONE_NEWNET),
        ("process namespace shared", libc::CLONE_NEWPID),
        ("IPC namespace shared", libc::CLONE_NEWIPC),
        ("mount namespace shared", libc::CLONE_NEWNS),
    ];
    let keep = libc::CLONE_VM | libc::CLONE_VFORK | libc::CLONE_PIDFD | libc::SIGCHLD;
    let calls = [
        ("no Landlock in the kernel", libc::SYS_landlock_create_ruleset),
        ("no seccomp", libc::SYS_seccomp),
        ("no mount", libc::SYS_mount),
        ("no pivot_root", libc::SYS_pivot_root),
        ("no capset", libc::SYS_capset),
        ("no setrlimit", libc::SYS_prlimit64),
        ("no close_range", libc::SYS_close_range),
    ];
    let mut cases: Vec<(&str, Launch)> = namespaces
        .map(|(n, forget)| (n, Launch { forget: forget & !keep, ..base.clone() }))
        .to_vec();
    cases.extend(calls.map(|(n, c)| (n, Launch { filter: without(c), ..base.clone() })));
    let hostile = Launch::new(&sibling("worker-hostile"), "lua");
    let thread = Some(CString::new("thread").unwrap());
    cases.push(("a second thread is running", Launch { hostile: true, extra_arg: thread, ..hostile }));
    for (name, launch) in cases {
        let r = Worker::spawn(&launch, policy).unwrap().run(b"return 'ran'", policy);
        t.row("", name, r.end == End::Refused, format!("{:?}: {}", r.end, r.text));
    }
}

fn outside(t: &mut Table, lang: &'static str, policy: &Policy) {
    let mut w = Worker::spawn(&Launch::new(&sibling("worker"), lang), policy).unwrap();
    assert!(w.wait_ready().is_ok());
    let proc = PathBuf::from(format!("/proc/{}", w.pid));
    let status = std::fs::read_to_string(proc.join("status")).unwrap();
    let field = |name: &str| {
        let line = status.lines().find(|l| l.starts_with(name)).unwrap();
        line.split_whitespace().last().unwrap().to_string()
    };
    let zero = "0000000000000000";
    let mut wrong = Vec::new();
    for (name, want) in [
        ("NoNewPrivs:", "1"), ("Seccomp:", "2"), ("Seccomp_filters:", "1"), ("Threads:", "1"),
        ("CapInh:", zero), ("CapPrm:", zero), ("CapEff:", zero), ("CapAmb:", zero), ("NSpid:", "1"),
    ] {
        if field(name) != want {
            wrong.push(format!("{name} {}", field(name)));
        }
    }
    let list = |p: &str| -> Vec<String> {
        let names = std::fs::read_dir(proc.join(p)).map(|d| d.flatten().collect());
        let names: Vec<std::fs::DirEntry> = names.unwrap_or_default();
        names.iter().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
    };
    let (fds, root) = (w.open_descriptors(), list("root"));
    let net = std::fs::read_to_string(proc.join("net/dev")).unwrap();
    let cards = net.lines().skip(2).filter(|l| !l.trim().starts_with("lo:")).count();
    let pass = wrong.is_empty() && fds == [3] && root.is_empty() && cards == 0;
    let what = format!("open {fds:?}, root holds {} entries, {cards} network cards {wrong:?}", root.len());
    t.row(lang, "one thread, no capabilities, one descriptor", pass, what);
}

/// The launcher is killed while a script loops. The kernel must take the worker down with it.
fn parent_dies(t: &mut Table, lang: &str) {
    use std::io::{BufRead, BufReader};
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("orphan")
        .env("LAB_LANG", lang)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let pid: i32 = line.trim().parse().unwrap();
    let alive = |pid| {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        !stat.is_empty() && !stat.contains(") Z")
    };
    std::thread::sleep(Duration::from_millis(30));
    let was_running = alive(pid);
    let start = Instant::now();
    child.kill().unwrap();
    child.wait().unwrap();
    while alive(pid) && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_micros(200));
    }
    let ms = start.elapsed().as_secs_f64() * 1e3;
    let what = format!("looping worker was {}, gone after {ms:.1} ms",
        if was_running { "running" } else { "NOT running" });
    t.row(lang, "launcher killed, worker goes too", was_running && ms < 1000.0, what);
}

pub fn orphan() {
    let lang = LANGS.into_iter().find(|l| std::env::var("LAB_LANG").as_deref() == Ok(l)).unwrap();
    let policy = Policy { time_ms: 20_000, ..Policy::default() };
    let mut w = Worker::spawn(&Launch::new(&sibling("worker"), lang), &policy).unwrap();
    assert!(w.wait_ready().is_ok());
    println!("{}", w.pid);
    let script: &[u8] = if lang == "js" { b"while (true) {}" } else { b"while true do end" };
    w.run(script, &policy);
}
