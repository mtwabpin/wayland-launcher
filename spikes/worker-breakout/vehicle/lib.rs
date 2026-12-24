//! Trimmed crate root for the attacker-B vehicle. host.rs, sandbox.rs and proto.rs are copied
//! BYTE-FOR-BYTE from spikes/worker at build time by run-native.sh; only the engine is dropped.
//! `now_ns`, `MIB` and `layer` are copied verbatim from spikes/worker/src/lib.rs.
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

pub mod layer {
    pub const CLEAN: u32 = 1;
    pub const USER: u32 = 2;
    pub const NET: u32 = 4;
    pub const PID: u32 = 8;
    pub const ROOT: u32 = 16;
    pub const LANDLOCK: u32 = 32;
    pub const SECCOMP: u32 = 64;
    pub const RLIMIT: u32 = 128;
    pub const ALL: u32 = 255;
}
