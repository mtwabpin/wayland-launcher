//! Milestone 0 prototype: one sandboxed Lua or JavaScript worker process per plugin run.
//!
//! `host` is the launcher's side: it starts workers, holds the permissions and enforces the limits.
//! `sandbox` and `engine` run inside the worker. The worker asks, the host answers.
#[cfg(feature = "hostile")]
pub mod attacks;
pub mod engine;
pub mod host;
pub mod proto;
pub mod sandbox;

pub const MIB: u64 = 1024 * 1024;

/// CLOCK_MONOTONIC in nanoseconds, comparable between host and worker.
pub fn now_ns() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

/// The sandbox layers. The normal worker always uses `ALL` and has no way to ask for less.
pub mod layer {
    /// Empty environment, and every descriptor closed except the socket.
    pub const CLEAN: u32 = 1;
    /// Own user namespace, all capabilities dropped.
    pub const USER: u32 = 2;
    /// Empty network namespace.
    pub const NET: u32 = 4;
    /// Own process, IPC, host name and cgroup namespaces.
    pub const PID: u32 = 8;
    /// Own mount namespace whose root is an empty read-only tmpfs.
    pub const ROOT: u32 = 16;
    pub const LANDLOCK: u32 = 32;
    pub const SECCOMP: u32 = 64;
    pub const RLIMIT: u32 = 128;
    pub const ALL: u32 = 255;
    pub const NAMES: [(u32, &str); 8] = [
        (CLEAN, "clean"),
        (USER, "user"),
        (NET, "net"),
        (PID, "pid"),
        (ROOT, "root"),
        (LANDLOCK, "landlock"),
        (SECCOMP, "seccomp"),
        (RLIMIT, "rlimit"),
    ];
}
