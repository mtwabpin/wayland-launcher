//! What a new worker gets from the launcher that starts it: its socket, and nothing of how the launcher handles signals.
mod common;
use common::worker;
use launcher_plugins::process::{Spawner, Wake};
use seccompiler::{BpfProgram, SeccompAction, SeccompFilter};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// A handler of the launcher ran in a new worker, which still has the launcher's memory at that moment.
static ASTRAY: AtomicBool = AtomicBool::new(false);

extern "C" fn handler(_: libc::c_int) {
    // SAFETY: it returns a number and nothing else, and a handler may call it (signal-safety(7)).
    let me = unsafe { libc::getpid() };
    // Every worker is process 1 of its namespace.
    if me == 1 {
        ASTRAY.store(true, Ordering::Relaxed);
    }
}

#[test]
fn signals_of_the_launcher() {
    // SAFETY: the handler only calls what a handler may, and stores to an atomic. The other two calls take plain numbers. A group of our own,
    // because the signals below go to everybody in it.
    unsafe {
        libc::setpgid(0, 0);
        assert_eq!(libc::getpgrp(), libc::getpid());
        libc::signal(libc::SIGURG, handler as *const () as libc::sighandler_t);
        libc::signal(libc::SIGUSR1, libc::SIG_IGN);
    }
    let spawner = Spawner::new(&worker());
    let done = AtomicBool::new(false);
    let all: Vec<Result<String, String>> = std::thread::scope(|scope| {
        // Without a pause, so that some reach a worker while it starts. Who doesn't handle this signal doesn't notice it.
        scope.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                // SAFETY: plain numbers. 0 is our own group.
                unsafe { libc::kill(0, libc::SIGURG) };
            }
        });
        let status = |_| {
            let mut w = spawner.spawn("lua")?;
            w.wait_ready(Instant::now() + Duration::from_secs(10), &*Wake::new()?).map_err(|e| format!("{e:?}"))?;
            std::fs::read_to_string(format!("/proc/{}/status", w.pid)).map_err(|e| e.to_string())
        };
        let all = (0..20).map(status).collect();
        done.store(true, Ordering::Relaxed);
        all
    });

    assert!(!ASTRAY.load(Ordering::Relaxed), "a handler of the launcher ran in a worker");
    // What Rust itself sets when a program starts: it ignores one, and handles two to notice a stack that is full.
    let bit = |signal: i32| 1u64 << (signal - 1);
    let want = [("SigBlk:", 0), ("SigIgn:", bit(libc::SIGPIPE)), ("SigCgt:", bit(libc::SIGSEGV) | bit(libc::SIGBUS))];
    for status in all {
        let status = status.unwrap();
        let got = want.map(|(name, _)| {
            (name, status.lines().find_map(|l| l.strip_prefix(name)).and_then(|n| u64::from_str_radix(n.trim(), 16).ok()).unwrap())
        });
        assert!(got == want, "got {got:x?}, not {want:x?}");
    }
}

/// Without its socket in the right place, the worker would talk to whatever file the launcher has there.
#[test]
fn no_worker_without_its_socket() {
    let _taken = std::fs::File::open("/dev/null").unwrap(); // So that the socket isn't in the right place by chance.
    let rules = [(libc::SYS_dup2, vec![]), (libc::SYS_dup3, vec![])].into_iter().collect();
    let arch = std::env::consts::ARCH.try_into().unwrap();
    let filter: BpfProgram =
        SeccompFilter::new(rules, SeccompAction::Allow, SeccompAction::Errno(libc::EPERM as u32), arch).unwrap().try_into().unwrap();
    // For this thread and those it starts from here on, and that is the one that starts workers.
    seccompiler::apply_filter(&filter).unwrap();
    let e = Spawner::new(&worker()).spawn("lua").err();
    assert!(e.as_ref().is_some_and(|e| e.contains("can't hand over the socket: Operation not permitted")), "{e:?}");
}
