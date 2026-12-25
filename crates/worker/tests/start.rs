//! What a new worker gets from the launcher that starts it.
mod common;
use common::worker;
use launcher_plugins::process::Spawner;
use seccompiler::{BpfProgram, SeccompAction, SeccompFilter};

/// Without its socket in the right place, the worker would talk to whatever file the launcher has there.
#[test]
fn no_worker_without_its_socket() {
    let _taken = std::fs::File::open("/dev/null").unwrap(); // So that the socket isn't in the right place by chance.
    let rules = [(libc::SYS_dup2, vec![]), (libc::SYS_dup3, vec![])].into_iter().collect();
    let arch = std::env::consts::ARCH.try_into().unwrap();
    let filter: BpfProgram = SeccompFilter::new(rules, SeccompAction::Allow, SeccompAction::Errno(libc::EPERM as u32), arch).unwrap().try_into().unwrap();
    // For this thread and those it starts from here on, and that is the one that starts workers.
    seccompiler::apply_filter(&filter).unwrap();
    let e = Spawner::new(&worker()).spawn("lua").err();
    assert!(e.as_ref().is_some_and(|e| e.contains("can't hand over the socket: Operation not permitted")), "{e:?}");
}
