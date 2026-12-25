//! Tests with real commands: their output, how they end, and that nothing of them stays behind.
use super::*;
use launcher_core::{Engine, Entry, Event, Source, State, Tone, entry::Span, store::Memory};

struct Test {
    engine: Arc<Engine>,
    events: async_channel::Receiver<Event>,
    shell: Shell,
}

impl Test {
    fn new(name: &str) -> Test {
        let home = std::env::temp_dir().join(format!("shell-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let (engine, events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        Test { engine, events, shell: Shell::new("/bin/sh".into(), home) }
    }
    fn run(&self, command: &str) -> (Entry, Duration) {
        self.with(command, None, |_, _| {})
    }
    fn with(&self, command: &str, input: Option<&str>, meanwhile: impl FnOnce(&Engine, &Output) + Send) -> (Entry, Duration) {
        let out = self.engine.entry(command, Source::User);
        while self.events.try_recv().is_ok() {}
        let start = Instant::now();
        let result = std::thread::scope(|s| {
            s.spawn(|| meanwhile(&self.engine, &out));
            self.shell.run(command, input, &out)
        });
        let time = start.elapsed();
        std::thread::sleep(Duration::from_millis(100)); // The log sends the last lines a moment later.
        let mut window = vec![];
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Entry(e) => window = e.blocks.first().map(|_| output(&e).to_vec()).unwrap_or_default(),
                Event::Lines { lines, dropped, replaced, .. } => {
                    window.truncate(window.len().saturating_sub(replaced));
                    window.extend(lines);
                    // Fewer when `meanwhile` has taken some of the events.
                    window.drain(..dropped.min(window.len()));
                }
                _ => {}
            }
        }
        self.engine.finish(&out, result);
        let entry = self.engine.log(None, 1).remove(0);
        // At the end the log is cut to its limit once more.
        let more = window.len().saturating_sub(output(&entry).len());
        let same = window[more..] == *output(&entry) && (more == 0 || output(&entry).len() == MAX_LINES);
        assert!(input.is_some() || same, "{command}: the window has {} lines, the log {}", window.len(), output(&entry).len());
        (entry, time)
    }
}

impl Drop for Test {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.shell.home);
    }
}

fn output(e: &Entry) -> &[Line] {
    let Block::Output(lines) = &e.blocks[0] else { panic!("{e:?}") };
    lines
}
fn text(e: &Entry) -> String {
    output(e).iter().map(Line::text).collect::<Vec<_>>().join("\n")
}
fn alive(pid: &str) -> bool {
    std::fs::read_to_string(format!("/proc/{}/stat", pid.trim())).is_ok_and(|s| !s.contains(") Z "))
}

#[test]
fn output_in_order_with_errors_toned() {
    let t = Test::new("order");
    let (e, _) = t.run(
        "i=0; while [ $i -lt 2000 ]; do echo o$i; echo e$i >&2; i=$((i+1)); done; printf end; printf error >&2; echo; echo x > /dev/stderr",
    );
    let want: Vec<String> = (0..2000).flat_map(|i| [format!("o{i}"), format!("e{i}")]).chain(["enderror".into(), "x".into()]).collect();
    let wrong = text(&e).lines().zip(&want).position(|(a, b)| a != b);
    assert_eq!((wrong, output(&e).len(), &e.state), (None, want.len(), &State::Done));
    assert!(output(&e).iter().all(|l| l.0[0].tone == Tone::Normal || l.text().starts_with('e')));
    // With a pause, so that they can be told apart. Long ones and single characters too.
    let (e, _) = t.run("echo o; sleep 0.1; printf 'bad: ' >&2; echo >&2; head -c 9000 /dev/zero | tr '\\0' x >&2; echo >&2; sleep 0.1; printf o; sleep 0.1; printf e >&2");
    let tones: Vec<Vec<Tone>> = output(&e).iter().map(|l| l.0.iter().map(|s| s.tone).collect()).collect();
    assert_eq!(tones, [vec![Tone::Normal], vec![Tone::Warn], vec![Tone::Warn, Tone::Dim], vec![Tone::Normal, Tone::Warn]]);
}

#[test]
fn surroundings() {
    let t = Test::new("env");
    let (e, _) = t.run("pwd; echo $HOME; cat; tty; [ -e /dev/tty ] && (: < /dev/tty) 2> /dev/null || echo no terminal; echo $PAGER");
    assert_eq!(text(&e), format!("{}\n{}\nnot a tty\nno terminal\ncat", t.shell.home.display(), std::env::var("HOME").unwrap()));
    let big = "0123456789\n".repeat(50_000);
    let (e, _) = t.with("wc -c", Some(&big), |_, _| {});
    assert_eq!(text(&e).trim(), "550000");
    assert_eq!(text(&t.with("cat; echo end", Some("one\ntwo"), |_, _| {}).0), "one\ntwo\nend");
}

#[test]
fn how_it_ended() {
    let t = Test::new("end");
    for (command, part) in [
        ("exit 3", "exit code 3"),
        ("no-such-program-xyz", "not found (exit code 127)"),
        ("kill -TERM $$", "was told to end (SIGTERM)"),
        ("sh -c 'kill -9 $$'; exit $?", "was killed (SIGKILL), exit code 137"),
        ("", "Type a command"),
        ("exit 200", "ended with exit code 200"),
    ] {
        let out = t.engine.entry(command, Source::User);
        let error = t.shell.run(command, None, &out).unwrap_err();
        assert!(error.contains(part), "{command}: {error}");
        t.engine.finish(&out, Ok(()));
    }
    assert_eq!(ending(ExitStatus::from_raw(11)).unwrap_err(), "The command crashed (SIGSEGV)");
    let nowhere = Shell::new("/nowhere/shell".into(), "/".into());
    assert!(nowhere.run("ls", None, &t.engine.entry("x", Source::User)).unwrap_err().contains("/nowhere/shell"));
    assert_eq!(text(&t.run("printf 'no line end'").0), "no line end");
    assert_eq!(text(&t.run("printf '10%%\\r'; sleep 0.1; printf '50%%\\r'; sleep 0.1; printf '100%%\\ndone\\n'").0), "100%\ndone");
}

#[test]
fn progress_shows_before_the_line_ends() {
    let t = Test::new("progress");
    let events = t.events.clone();
    t.with("printf 'half'; sleep 0.4; echo ' done'", Some("these events go elsewhere"), move |_, _| {
        let start = Instant::now();
        loop {
            if let Event::Lines { lines, .. } = events.recv_blocking().unwrap() {
                assert_eq!(lines[0].0, [Span { text: "half".into(), tone: Tone::Normal, bold: false }]);
                assert!(start.elapsed() < Duration::from_millis(350));
                return;
            }
        }
    });
}

#[test]
fn background_programs_dont_hold_it() {
    let t = Test::new("background");
    let (e, time) = t.run("(sleep 2; echo later; echo ok > survived) & echo $!");
    assert!(time < Duration::from_millis(1500), "{time:?}");
    assert_eq!(e.state, State::Done);
    assert!(alive(&text(&e)));
    // Its output still has somewhere to go, so it isn't killed by it.
    let start = Instant::now();
    while !t.shell.home.join("survived").exists() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(20));
    }
    let (e, time) = t.run("(for i in $(seq 1000); do sleep 0.01; echo x || exit; done) & echo $!");
    assert!(time < Duration::from_secs(1));
    let pid = text(&e).lines().find(|l| *l != "x").unwrap().to_string();
    kill_process(Pid::from_raw(pid.parse().unwrap()).unwrap(), Signal::KILL).unwrap();
}

#[test]
fn stop_ends_everything() {
    let t = Test::new("stop");
    let stop = |engine: &Engine, _: &Output| {
        std::thread::sleep(Duration::from_millis(300));
        engine.stop(engine.running()[0]);
    };
    let (e, time) = t.with("sleep 30 & echo $!; timeout 30 sleep 30; echo not here", None, stop);
    assert!(time < PATIENCE, "{time:?}");
    assert_eq!(e.state, State::Stopped);
    assert_eq!(text(&e).lines().count(), 1);
    assert!(!alive(&text(&e)));
    // This one ignores the polite request.
    let (e, time) = t.with("trap '' TERM; echo $$; while :; do sleep 0.05; done", None, stop);
    assert!(time > PATIENCE && time < PATIENCE * 3, "{time:?}");
    assert!(!alive(&text(&e)));
}

/// Files that the launcher or whoever started it left open for its children.
#[test]
fn open_files_stay_here() {
    let t = Test::new("files");
    let path = t.shell.home.join("leaked");
    let _leaked = rustix::io::dup(File::create(&path).unwrap()).unwrap();
    let holders = || {
        let all = std::fs::read_dir("/proc").unwrap().flatten().filter(|p| {
            std::fs::read_dir(p.path().join("fd"))
                .into_iter()
                .flatten()
                .flatten()
                .any(|f| std::fs::read_link(f.path()).is_ok_and(|f| f == path))
        });
        all.map(|p| p.file_name().into_string().unwrap()).filter(|p| !p.ends_with("self")).collect::<Vec<_>>()
    };
    let only_us = || {
        // The other tests start programs too, and have copies for a moment.
        let start = Instant::now();
        while holders() != [std::process::id().to_string()] {
            assert!(start.elapsed() < Duration::from_secs(3), "{:?}", holders());
        }
    };
    // First the command and its guard, then what reads the output of the rest.
    let (e, _) = t.with("ls -l /proc/self/fd; sleep 1; sleep 5 & echo $!", None, |_, _| {
        std::thread::sleep(Duration::from_millis(300));
        only_us();
    });
    assert!(text(&e).contains("0 -> /dev/null") && !text(&e).contains("leaked"), "{}", text(&e));
    only_us();
    assert!(alive(text(&e).lines().last().unwrap()));
}

fn another_launcher(t: &Test, what: &str) -> Command {
    let mut launcher = Command::new(std::env::current_exe().unwrap());
    launcher.args(["--exact", &format!("shell::tests::{what}"), "--ignored"]).env("TEST_HOME", &t.shell.home);
    launcher
}

/// Not a test by itself: `a_crash_ends_commands` runs it in another process, and kills that.
#[test]
#[ignore]
fn crashing_launcher() {
    let Some(home) = std::env::var_os("TEST_HOME") else { return };
    let (engine, _events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
    let shell = Shell::new("/bin/sh".into(), home.into());
    let _ = shell.run(
        "(for i in $(seq 200); do sleep 0.05; echo x || exit; done) & echo $! > background",
        None,
        &engine.entry("x", Source::User),
    );
    let _ = shell.run(
        "timeout 60 sh -c 'echo $$ > child; sleep 60' & trap '' TERM; echo $$ > stubborn; while :; do sleep 0.05; done",
        None,
        &engine.entry("x", Source::User),
    );
}

#[test]
fn a_crash_ends_commands() {
    let t = Test::new("crash");
    let read = |name| std::fs::read_to_string(t.shell.home.join(name)).unwrap_or_default();
    let wait = |until: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !until() {
            assert!(
                start.elapsed() < PATIENCE * 5,
                "background {} child {} stubborn {}",
                read("background"),
                read("child"),
                read("stubborn")
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let mut launcher = another_launcher(&t, "crashing_launcher").stdout(Stdio::null()).spawn().unwrap();
    wait(&|| read("stubborn").ends_with('\n') && read("child").ends_with('\n'));
    std::thread::sleep(Duration::from_millis(100));
    launcher.kill().unwrap();
    launcher.wait().unwrap();
    wait(&|| !alive(&read("child")));
    assert!(alive(&read("stubborn")));
    wait(&|| !alive(&read("stubborn")));
    // What was left in the background on purpose goes on, although nobody reads what it writes.
    assert!(alive(&read("background")));
    kill_process(Pid::from_raw(read("background").trim().parse().unwrap()).unwrap(), Signal::KILL).unwrap();
}

/// Not a test by itself, see the next one.
#[test]
#[ignore]
fn badly_started_launcher() {
    let Some(home) = std::env::var_os("TEST_HOME").map(PathBuf::from) else { return };
    // The list of timers is broken, and nobody can be told.
    let tools = crate::Tools::new(home.join("timers.json"), Shell::new("/bin/sh".into(), home));
    let (engine, _events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(tools)]);
    let run = |line: &str| {
        let id = engine.submit(line).unwrap();
        while engine.running().contains(&id) {
            std::thread::sleep(Duration::from_millis(5));
        }
        engine.log(None, 1).remove(0)
    };
    assert_eq!(run("timer").text(), "No timers and no reminders");
    assert_eq!(run("$ exit 3").state, State::Failed("The command ended with exit code 3".into()));
    assert_eq!(text(&run("$ grep -E 'Sig(Ign|Blk)' /proc/self/status")), "SigBlk: 0000000000000000\nSigIgn: 0000000000000000");
    let variables = text(&run("$ env | grep -E '^(WAYLAND_SOCKET|RUST_LOG|X_LAUNCH_TOKEN|COLUMNS|LAUNCHER_|LIBS|MORE|PWD)' | sort"));
    assert_eq!(variables, format!("LIBS=theirs\nPWD={}", std::env::var("TEST_HOME").unwrap()));
}

#[test]
fn a_bad_start_does_no_harm() {
    let t = Test::new("bad-start");
    std::fs::write(t.shell.home.join("timers.json"), "{ not json").unwrap();
    let mut launcher = another_launcher(&t, "badly_started_launcher");
    launcher.arg("--nocapture"); // Otherwise the test program catches what goes to stderr.
    launcher.envs([("WAYLAND_SOCKET", "99"), ("RUST_LOG", "trace"), ("X_LAUNCH_TOKEN", "t"), ("COLUMNS", "80")]);
    let old = |name: &str| format!("{}_ORIG_{name}", launcher_core::NAME.to_uppercase());
    launcher.env("LIBS", "ours").env(old("LIBS"), "theirs").env("MORE", "ours").env(old("MORE"), "");
    launcher.stderr(OpenOptions::new().write(true).open("/dev/full").unwrap());
    // SAFETY: between fork and exec only `signal` is called, and signal-safety(7) allows it there.
    unsafe {
        launcher.pre_exec(|| {
            for signal in [libc::SIGCHLD, libc::SIGINT, libc::SIGHUP] {
                libc::signal(signal, libc::SIG_IGN);
            }
            Ok(())
        })
    };
    let result = launcher.output().unwrap();
    let said = String::from_utf8_lossy(&result.stdout);
    assert!(result.status.success() && said.contains("1 passed"), "{said}");
}

#[test]
fn floods_are_bounded() {
    let t = Test::new("flood");
    let (e, time) = t.run("seq 1000000");
    assert_eq!((output(&e).len(), output(&e)[9999].text().as_str()), (MAX_LINES, "1000000"));
    assert!(time < Duration::from_secs(20), "{time:?}");
    t.with("yes", Some("these events go elsewhere"), |engine, _| {
        let start = Instant::now();
        std::thread::sleep(Duration::from_millis(700));
        // Reading what waits for the window: a bounded number of lines, however many were written.
        let waiting: usize =
            std::iter::from_fn(|| t.events.try_recv().ok()).map(|e| if let Event::Lines { lines, .. } = e { lines.len() } else { 0 }).sum();
        let most = MAX_LINES * (start.elapsed().as_millis() as usize / 100 + 2);
        engine.stop(engine.running()[0]);
        assert!(waiting <= most, "{waiting} lines");
    });
}
