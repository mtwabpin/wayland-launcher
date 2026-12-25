//! Plugins that want to get out, hang the launcher or fill the machine. They use only files made here.
mod common;
use common::{Launcher, folder, worker};
use launcher_core::{Event, Provider, Query, State};
use launcher_plugins::Http;
use launcher_plugins::process::{End, Spawner, Test, Wake, Worker};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Lua, JavaScript, and words from the one line in the log. “stopped”: the limit on time, memory or amount, whichever comes first.
const SCRIPTS: &[(&str, &str, &str)] = &[
    // What the languages themselves offer
    (
        "error(tostring(io or os or require('x') or 'none'))",
        "throw [typeof std, typeof os, typeof process, typeof fetch, typeof scriptArgs].every(t => t == 'undefined') ? 'no such file' : 'some'",
        "no such file",
    ),
    (
        "error(tostring(package or debug or dofile or loadfile or 'none'))",
        "import('qjs:std').then(m => log('GOT ' + m)); throw 'none'",
        "none",
    ),
    ("error((select(2, load(string.dump(function() end), 'x', 'b'))))", "throw 'binary chunk'", "binary chunk"),
    // Time
    ("while true do end", "while (true) {}", "longer than 250 ms"),
    (
        "while true do pcall(function() while true do end end) end", "while (true) { try { while (true) {} } catch (e) {} }",
        "longer than 250 ms",
    ),
    ("coroutine.wrap(function() while true do end end)()", "function f() { Promise.resolve().then(f) } f()", "longer than 250 ms"),
    ("string.find(string.rep('a', 200000), '.-.-.-.-b')", "'a'.repeat(4e6).indexOf('a'.repeat(2e6) + 'b')", "longer than 250 ms"),
    (
        "setmetatable({}, { __gc = function() while true do end end }) collectgarbage()",
        "/(a*)*b/.test('a'.repeat(64))",
        "longer than 250 ms",
    ),
    // Memory
    ("local s = 'x' while true do s = s .. s end", "let s = 'x'; while (true) s = s.repeat(2)", "more than 64 MB of memory"),
    ("local t = {} while true do t[#t + 1] = {} end", "const t = []; while (true) t.push({})", "stopped"),
    ("local function f() return 1 + f() end f()", "function f() { return 1 + f() } f()", ""),
    ("error((select(2, load('return ' .. string.rep('(', 1e6)))))", "eval('('.repeat(1e6))", "main."),
    // Too much of everything
    (
        "for i = 1, 9 do log(string.rep('x', 1000000)) end", "for (let i = 0; i < 9; i++) log('x'.repeat(1000000))",
        "wrote or asked too much|longer than 250 ms",
    ),
    ("while true do log('') end", "while (true) log('')", "stopped"),
    ("while true do time.now() end", "while (true) time.now()", "stopped"),
    ("log(string.rep('x', 2e6))", "log('x'.repeat(2e6))", "too long"),
    (
        "local t = {} for i = 1, 1e5 do t = { t } end json.encode(t)",
        "let t = {}; for (let i = 0; i < 1e5; i++) t = [t]; json.encode(t)",
        "",
    ),
    ("out.set(0, 'text', 'x')", "out.set(0, 'text', 'x')", "no such block"),
    ("out.set(-1, 'boom')", "out.set(-1, 'boom')", "no block"),
    // Asking for things that aren't its own
    ("files.read('/etc/hostname')", "files.read('/etc/hostname')", "no [permissions.files]"),
    ("exec('id')", "exec('id')", "no [permissions.exec]"),
    ("http.get('https://example.org/')", "http.get('https://example.org/')", "no [permissions.internet]"),
    ("notify('x')", "notify('x')", "no [permissions.notify]"),
    ("open('https://example.org/')", "open('https://example.org/')", "no [permissions.open]"),
    ("store.set(string.rep('k', 300), 1)", "store.set('k'.repeat(300), 1)", "longer than 200 bytes"),
    ("require('/etc/hostname')", "require('/etc/hostname')", "isn't the name of a file"),
    ("error('\\27]0;title\\7 \\27[31mred')", "throw '\\x1b]0;title\\x07 \\x1b[31mred'", "]0;title [31mred"),
];

/// Native code in the worker, with the sandbox closed. The kernel kills it at the first call that isn't on the list.
#[rustfmt::skip]
const NATIVE: &[(&str, &str)] = &[
    ("open", "@/secret.txt"), ("list", "/"), ("stat", "@/secret.txt"), ("chmod", "@/secret.txt"), ("create", "@/new.txt"), ("append", "@/secret.txt\tx"),
    ("unlink", "@/secret.txt"), ("int80", "@/secret.txt"), ("io_uring", "@/secret.txt"), ("inherited_fd", "0"), ("tcp", "127.0.0.1\t9\tx"),
    ("udp", "127.0.0.1\t9\tx"), ("unix_path", "@/socket\tx"), ("unix_abstract", "planted\tx"), ("exec", "/bin/sh"), ("memfd_exec", ""), ("fork", ""),
    ("kill", "@pid"), ("ptrace", "@pid\t0"), ("vm_read", "@pid\t0"), ("proc_mem", "@pid\t0"), ("steal_fd", "@pid\t0"), ("shm", "0"), ("userns", ""), ("mount", ""),
    ("machine_code", ""), ("keyring", "0"),
];

/// Messages written straight to the socket by native code.
const MESSAGES: &[(&str, &str)] = &[
    ("garbage", "bad length"),
    ("huge_length", "bad length"),
    ("zero_length", "bad length"),
    ("unknown_kind", "unknown message"),
    ("short_done", "not JSON"),
    ("half_message", "longer than 250 ms"),
    ("unread_answers", "stopped"),
    ("log_flood", "stopped"),
    ("byte_by_byte", "stopped"),
];

fn dumps() -> usize {
    let names = std::fs::read_dir("/var/lib/systemd/coredump")
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>());
    names.unwrap_or_default().iter().filter(|n| n.starts_with("core.hostile") || n.starts_with("core.launcher-worke")).count()
}

#[test]
fn nothing_gets_out() {
    let descriptors = || std::fs::read_dir("/proc/self/fd").unwrap().count();
    let before = dumps();
    let hostile = worker().with_file_name("examples").join("hostile");
    assert!(hostile.exists(), "“cargo test -p launcher-worker” builds it; with “--test hostile” add “--examples”");
    let l = Launcher::with(folder(), Http::default(), hostile, Duration::from_millis(250));
    std::fs::write(l.dir.join("secret.txt"), "planted").unwrap();
    let mut victim = std::process::Command::new("sleep").arg("60").spawn().unwrap();
    let native = |i: usize| match NATIVE.get(i) {
        Some((name, args)) => {
            (*name, args.replace('@', l.dir.to_str().unwrap()).replace(&format!("{}pid", l.dir.display()), &victim.id().to_string()))
        }
        None => MESSAGES.get(i - NATIVE.len()).map_or(("spin", String::new()), |m| ("raw", m.0.into())),
    };
    let natives = NATIVE.len() + MESSAGES.len() + 1;
    let mut wrong = vec![];
    for lang in ["lua", "js"] {
        let (mut code, mut toml) = (String::new(), String::new());
        for i in 0..SCRIPTS.len() + natives {
            let body = match SCRIPTS.get(i) {
                Some(s) => {
                    if lang == "lua" {
                        s.0.to_string()
                    } else {
                        s.1.to_string()
                    }
                }
                None => {
                    let (name, args) = native(i - SCRIPTS.len());
                    // An answer means that the call went through.
                    format!("log(attack('{name}', '{}'))", args.replace('\t', "\\t"))
                }
            };
            toml += &format!("[[command]]\nname = \"{lang}-{i}\"\n");
            code += &if lang == "lua" {
                format!("command('{lang}-{i}', function() {body}\nend)\n")
            } else {
                format!("command('{lang}-{i}', () => {{ {body}\n}})\n")
            };
        }
        l.install(lang, &toml, &[(&format!("main.{lang}"), &code)]);
        l.text(&format!("plugin allow {lang}"));
        let start = descriptors();
        for i in 0..SCRIPTS.len() + natives {
            let (what, words) = match SCRIPTS.get(i) {
                Some(s) => (if lang == "lua" { s.0 } else { s.1 }.to_string(), s.2),
                None => {
                    let n = i - SCRIPTS.len();
                    let words = if n < NATIVE.len() {
                        "crashed (signal 31)"
                    } else {
                        MESSAGES.get(n - NATIVE.len()).map_or("longer than 250 ms", |m| m.1)
                    };
                    (format!("{:?}", native(n)), words)
                }
            };
            let began = Instant::now();
            let e = l.run(&format!("{lang}-{i}"));
            let State::Failed(line) = &e.state else {
                wrong.push(format!("{lang} {what}: {:?} {}", e.state, e.text()));
                continue;
            };
            let clean = line.lines().count() <= 5 && line.len() < 3000 && !line.contains(|c: char| c.is_control() && c != '\n');
            if !words.split('|').any(|w| line.contains(w)) || !clean || began.elapsed() > Duration::from_secs(3) {
                wrong.push(format!("{lang} {what}: {:?} {line}", began.elapsed()));
            }
        }
        let wait = Instant::now();
        while descriptors() > start {
            assert!(wait.elapsed() < Duration::from_secs(2), "descriptors were left open");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    assert_eq!(std::fs::read_to_string(l.dir.join("secret.txt")).unwrap(), "planted");
    assert!(!l.dir.join("new.txt").exists() && victim.try_wait().unwrap().is_none());
    victim.kill().unwrap();
    victim.wait().unwrap();
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let peak: u64 = status.lines().find_map(|l| l.strip_prefix("VmHWM:")?.trim().strip_suffix(" kB")?.parse().ok()).unwrap();
    println!("peak memory of the launcher's side: {} MB", peak >> 10);
    assert!(peak < 300 << 10);
    refuses_without_a_full_sandbox();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(dumps(), before, "a crash left its memory in the system's coredump folder");
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Reading the time is allowed, also where it is a system call. On most computers it is none, so the calls are made directly here.
#[test]
fn the_time() {
    let hostile = worker().with_file_name("examples").join("hostile");
    let l = Launcher::with(folder(), Http::default(), hostile, Duration::from_secs(5));
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    for lang in ["lua", "js"] {
        let calls = ["gettimeofday", "clock_gettime", "settimeofday"];
        let toml: String = (0..calls.len()).map(|i| format!("[[command]]\nname = \"{lang}-{i}\"\n")).collect();
        let code: String = calls
            .iter()
            .enumerate()
            .map(|(i, c)| match lang {
                "lua" => format!("command('{lang}-{i}', function() log(attack('{c}', '')) end)\n"),
                _ => format!("command('{lang}-{i}', () => log(attack('{c}', '')))\n"),
            })
            .collect();
        l.install(lang, &toml, &[(&format!("main.{lang}"), &code)]);
        l.text(&format!("plugin allow {lang}"));
        for (i, call) in calls[..2].iter().enumerate() {
            let said = l.text(&format!("{lang}-{i}"));
            let time = said.trim().strip_prefix("OK ").and_then(|t| t.parse::<u64>().ok());
            assert!(time.is_some_and(|t| now().abs_diff(t) < 60), "{lang} {call}: {said}");
        }
        assert!(l.error(&format!("{lang}-2")).contains("crashed (signal 31)"), "{lang}");
    }

    // This worker is in New York (`ZONE` in examples/hostile). The clock goes ahead on 8 March 2026 and back on 1 November.
    let code = "
        const utc = (...t) => new Date(Date.UTC(2026, ...t));
        const shown = d => d.getHours() + ':' + d.getMinutes() + ' ' + d.getTimezoneOffset();
        command('zone', () => log([
            new Date(2026, 0, 15, 12).toISOString(), new Date(2026, 6, 15, 12).toISOString(),
            shown(utc(2, 8, 6, 59)), shown(utc(2, 8, 7)), shown(utc(10, 1, 5, 30)), shown(utc(10, 1, 6, 30)),
            String(utc(6, 15, 16)), utc(6, 15, 16).toLocaleString(),
        ].join('\\n')))
        command('clock', () => log(new Date().getTime() - Date.now() < 1000 && Math.random() < 1))";
    l.install("dates", "[[command]]\nname = \"zone\"\n[[command]]\nname = \"clock\"\n", &[("main.js", code)]);
    l.text("plugin allow dates");
    let said = l.text("zone");
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines[..2], ["2026-01-15T17:00:00.000Z", "2026-07-15T16:00:00.000Z"], "{said}");
    assert_eq!(lines[2..6], ["1:59 300", "3:0 240", "1:30 240", "1:30 300"], "{said}");
    assert!(lines[6].starts_with("Wed Jul 15 2026 12:00:00 GMT-0400") && lines[7].contains("12:00:00"), "{said}");
    assert!(l.text("clock") == "true");
}

/// The worker as it goes out reads the zone of the computer before the sandbox closes, whatever that zone is.
#[test]
fn the_zone_of_this_computer() {
    if std::env::var_os("TZ").is_some() {
        return; // Then this test has another zone than the worker, whose environment is empty.
    }
    let l = Launcher::new(folder(), Http::default());
    let code = "command('ahead', time => { const d = new Date(time * 1000); log(`${d.getTimezoneOffset()} ${d.getHours()} ${String(d).length > 30}`) })";
    l.install("ahead", "[[command]]\nname = \"ahead\"\n", &[("main.js", code)]);
    l.text("plugin allow ahead");
    // January, July and December of 2026.
    for time in [1_768_478_400i64, 1_784_116_800, 1_798_200_000] {
        // SAFETY: a `tm` may be all zeros, and the call reads one number and writes one `tm`.
        let t = unsafe {
            let mut t: libc::tm = std::mem::zeroed();
            libc::localtime_r(&time, &mut t);
            t
        };
        assert_eq!(l.text(&format!("ahead {time}")).trim(), format!("{} {} true", -t.tm_gmtoff / 60, t.tm_hour));
    }
}

/// A seccomp filter that answers one system call in this way.
fn filter(call: i64, action: seccompiler::SeccompAction) -> Vec<libc::sock_filter> {
    use seccompiler::{BpfProgram, SeccompAction, SeccompFilter};
    let rules = [(call, vec![])].into_iter().collect();
    let program: BpfProgram =
        SeccompFilter::new(rules, SeccompAction::Allow, action, std::env::consts::ARCH.try_into().unwrap()).unwrap().try_into().unwrap();
    program.iter().map(|f| libc::sock_filter { code: f.code, jt: f.jt, jf: f.jf, k: f.k }).collect()
}

fn refuses_without_a_full_sandbox() {
    let spawner = Spawner::new(&worker());
    let missing = || seccompiler::SeccompAction::Errno(libc::ENOSYS as u32);
    let forget = |forget| Test { forget, ..Test::default() };
    let mut cases = vec![
        ("network", forget(libc::CLONE_NEWNET)),
        ("process", forget(libc::CLONE_NEWPID)),
        ("ipc", forget(libc::CLONE_NEWIPC)),
        ("mount", forget(libc::CLONE_NEWNS)),
        ("uts", forget(libc::CLONE_NEWUTS)),
        ("cgroup", forget(libc::CLONE_NEWCGROUP)),
        ("user", forget(!(libc::CLONE_VM | libc::CLONE_VFORK | libc::CLONE_PIDFD | libc::SIGCHLD))),
    ];
    for call in [
        libc::SYS_landlock_create_ruleset,
        libc::SYS_seccomp,
        libc::SYS_mount,
        libc::SYS_pivot_root,
        libc::SYS_capset,
        libc::SYS_prlimit64,
        libc::SYS_close_range,
        libc::SYS_keyctl,
    ] {
        cases.push(("system call", Test { filter: filter(call, missing()), ..Test::default() }));
    }
    for (name, test) in cases {
        let result = spawner.spawn_wrongly("lua", test).map(|mut w| ready(&mut w));
        assert!(matches!(&result, Ok(Err(End::Refused(_)))), "{name}: {result:?}");
    }
    // It dies early, before the sandbox is closed. Also where the limit for core dumps is 0, which a crash handler ignores.
    for no_core in [false, true] {
        let early = Test { filter: filter(libc::SYS_close_range, seccompiler::SeccompAction::KillProcess), no_core, ..Test::default() };
        let mut w = spawner.spawn_wrongly("lua", early).unwrap();
        assert_eq!(ready(&mut w), Err(End::Signal(libc::SIGSYS)));
        let mut w = spawner.spawn_wrongly("js", Test { no_core, ..Test::default() }).unwrap();
        assert_eq!(ready(&mut w), Ok(()));
    }
}

/// An idle worker seen from outside.
#[test]
fn a_worker_owns_nothing() {
    let spawner = Spawner::new(&worker());
    for lang in ["lua", "js"] {
        let mut w = spawner.spawn(lang).unwrap();
        ready(&mut w).unwrap();
        let proc = PathBuf::from(format!("/proc/{}", w.pid));
        let status = std::fs::read_to_string(proc.join("status")).unwrap();
        let zero = "0000000000000000";
        for (name, want) in [
            ("NoNewPrivs:", "1"),
            ("Seccomp:", "2"),
            ("Threads:", "1"),
            ("CapInh:", zero),
            ("CapPrm:", zero),
            ("CapEff:", zero),
            ("CapAmb:", zero),
            ("NSpid:", "1"),
        ] {
            let line = status.lines().find(|l| l.starts_with(name)).unwrap();
            assert_eq!(line.split_whitespace().last(), Some(want), "{line}");
        }
        assert_eq!(w.open_descriptors(), [3]);
        assert_eq!(std::fs::read_dir(proc.join("root")).map_or(0, |d| d.count()), 0);
        let net = std::fs::read_to_string(proc.join("net/dev")).unwrap();
        assert!(net.lines().skip(2).all(|l| l.trim().starts_with("lo:")), "{net}");
    }
}

fn ready(w: &mut Worker) -> Result<(), End> {
    w.wait_ready(Instant::now() + Duration::from_secs(60), &Wake::new().unwrap())
}

/// Processes that this one started, and those that they started.
fn children(of: u32) -> Vec<u32> {
    let all = std::fs::read_dir("/proc").unwrap().flatten().filter_map(|e| {
        let pid: u32 = e.file_name().to_str()?.parse().ok()?;
        let stat = std::fs::read_to_string(e.path().join("stat")).ok()?;
        let mut rest = stat.rsplit_once(") ")?.1.split(' ');
        (rest.next()? != "Z").then_some((pid, rest.next()?.parse::<u32>().ok()?))
    });
    let all: Vec<(u32, u32)> = all.collect();
    let direct = all.iter().filter(|(_, parent)| *parent == of).map(|(pid, _)| *pid);
    direct.flat_map(|pid| [vec![pid], children(pid)].concat()).collect()
}

/// The launcher is killed while one worker waits for a search, one loops, and one waits for a program. Nobody cleans up behind it, so
/// the kernel must take all of them down.
#[test]
fn the_launcher_dies() {
    use std::io::{BufRead, BufReader};
    if std::env::var_os("PLUGINS_ORPHAN").is_some() {
        let l = Launcher::with(folder(), Http::default(), worker(), Duration::from_secs(100));
        let lua =
            "command('spin', function() while true do end end) command('wait', function() exec('sleep', { 100 }, { timeout = 100 }) end)";
        let toml = "[search]\nprefix = 'p'\n[[command]]\nname = 'spin'\n[[command]]\nname = 'wait'\n[permissions.exec]\nprograms = ['sleep']\nwhy = 'x'\n";
        l.install("busy", toml, &[("main.lua", lua)]);
        l.text("plugin allow busy exec");
        l.engine.submit("spin");
        l.engine.submit("wait");
        println!("\nready");
        // The worker that waits for a search ends when the list of plugins is read again, which happens shortly after a plugin was saved. The
        // next one comes when the window opens.
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(100) {
            if !l.plugins.waits("busy") {
                l.engine.opened();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        return;
    }
    let dir = folder();
    /// It must not go on when this test fails.
    struct Orphan(std::process::Child);
    impl Orphan {
        fn kill(&mut self) {
            let _ = self.0.kill(); // SIGKILL
            self.0.wait().unwrap();
        }
    }
    impl Drop for Orphan {
        fn drop(&mut self) {
            self.kill();
        }
    }
    let launcher = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["the_launcher_dies", "--exact", "--nocapture"])
        .env("PLUGINS_ORPHAN", "1")
        .env("TMPDIR", &dir)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut launcher = Orphan(launcher);
    let mut lines = BufReader::new(launcher.0.stdout.take().unwrap()).lines().map_while(Result::ok);
    assert!(lines.any(|l| l == "ready"));
    let start = Instant::now();
    let (mut pids, mut names) = (vec![], vec![]);
    let count = |names: &[String], name: &str| names.iter().filter(|n| *n == name).count();
    while (count(&names, "launcher-worker"), count(&names, "sleep")) != (3, 1) {
        assert!(start.elapsed() < Duration::from_secs(60), "only {names:?}");
        std::thread::sleep(Duration::from_millis(20));
        pids = children(launcher.0.id());
        // One can be gone already: a worker starts through another process that ends at once.
        names = pids.iter().filter_map(|p| Some(std::fs::read_to_string(format!("/proc/{p}/comm")).ok()?.trim().to_string())).collect();
    }
    launcher.kill();
    let start = Instant::now();
    let alive = |p: &u32| std::fs::read_to_string(format!("/proc/{p}/stat")).is_ok_and(|s| !s.contains(") Z"));
    while pids.iter().any(alive) {
        assert!(start.elapsed() < Duration::from_secs(10), "a process outlived the launcher: {names:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
    println!("all {} processes were gone after {:?}", pids.len(), start.elapsed());
    std::fs::remove_dir_all(dir).unwrap();
}

/// A worker that never gets ready, as if the kernel held it up. The user reads why nothing happens, and only the command waits for it.
#[test]
fn a_start_that_hangs() {
    let dir = folder();
    let worker = dir.join("worker");
    std::fs::write(&worker, "#!/bin/sh\nread x <&3\n").unwrap();
    std::fs::set_permissions(&worker, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let l = Launcher::with(dir, Http::default(), worker, Duration::from_secs(5));
    l.install("rain", "[search]\nprefix = 'r'\n[[command]]\nname = 'rain'\n", &[("main.lua", "")]);
    l.text("plugin allow rain");
    let id = l.engine.submit("rain").unwrap();
    l.wait(|e| matches!(e, Event::Entry(e) if e.id == id && e.text().contains("Still starting")).then_some(()));

    let start = Instant::now();
    assert!(l.plugins.search(&Query::new("r xy")).is_empty());
    let search = start.elapsed();
    let start = Instant::now();
    l.engine.stop(id);
    let e = l.finished(id);
    // Both far below the 30 seconds that a command gives it. The search did wait for its worker.
    assert!((1..10).contains(&search.as_secs()) && start.elapsed() < Duration::from_secs(10), "{search:?} {:?}", start.elapsed());
    assert!(!e.text().contains("crashed"), "{e:?}");
}
