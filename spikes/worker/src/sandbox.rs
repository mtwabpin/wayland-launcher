//! The worker's side of the sandbox. `enter` runs before the worker has seen any script.
//!
//! The host has already created the namespaces with clone(), which is the only cheap way into a new
//! process namespace. Everything here is checked: a layer that is missing means the worker leaves.
//!
//! Order matters:
//! 1. Check that we are alone: one thread (Landlock and seccomp bind one thread) and new namespaces.
//! 2. Empty root, while we still hold CAP_SYS_ADMIN in our own user namespace. Landlock forbids mounts.
//! 3. Drop capabilities, set limits, no_new_privs.
//! 4. Landlock, which needs a descriptor and system calls that seccomp then forbids.
//! 5. Close the last descriptors, then seccomp as the final step.
use crate::{layer, proto};
use landlock::{
    ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, Ruleset, RulesetAttr, RulesetStatus,
    Scope,
};
use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule,
};
use std::ffi::CStr;
use std::io::Error;

pub const NAMESPACES: [(&CStr, u32); 7] = [
    (c"/proc/self/ns/user", layer::USER),
    (c"/proc/self/ns/net", layer::NET),
    (c"/proc/self/ns/pid", layer::PID),
    (c"/proc/self/ns/ipc", layer::PID),
    (c"/proc/self/ns/uts", layer::PID),
    (c"/proc/self/ns/cgroup", layer::PID),
    (c"/proc/self/ns/mnt", layer::ROOT),
];

fn stat(path: &CStr) -> Result<libc::stat, String> {
    let mut st = unsafe { std::mem::zeroed() };
    ok(unsafe { libc::stat(path.as_ptr(), &mut st) }, path.to_str().unwrap()).map(|_| st)
}

/// The identity of each namespace this process is in.
pub fn namespace_ids() -> Result<Vec<u64>, String> {
    NAMESPACES.iter().map(|(p, _)| stat(p).map(|s| s.st_ino)).collect()
}

fn ok(rc: libc::c_int, what: &str) -> Result<(), String> {
    if rc < 0 { Err(format!("{what}: {}", Error::last_os_error())) } else { Ok(()) }
}

pub struct Limits {
    pub mem_bytes: u64,
    pub cpu_seconds: u64,
}

/// Returns the time after each step: checks, root, limits, Landlock, seccomp.
pub fn enter(layers: u32, host_ns: &[u64], lim: &Limits) -> Result<[u64; 5], String> {
    let on = |l: u32| layers & l != 0;
    let mut t = [0; 5];

    if on(layer::CLEAN) {
        ok(unsafe { libc::close_range(4, u32::MAX, 0) }, "close_range")?;
        if unsafe { !(*environ()).is_null() } {
            return Err("the environment is not empty".into());
        }
        // A new, empty key ring instead of the session's.
        let join = libc::KEYCTL_JOIN_SESSION_KEYRING;
        ok(unsafe { libc::syscall(libc::SYS_keyctl, join, 0) } as i32, "key ring")?;
    }
    // Two links plus one per thread.
    if stat(c"/proc/self/task")?.st_nlink != 3 {
        return Err("more than one thread is running".into());
    }
    let mine = namespace_ids()?;
    for (i, (name, l)) in NAMESPACES.iter().enumerate() {
        if on(*l) && host_ns.get(i).is_none_or(|h| *h == mine[i]) {
            return Err(format!("{} is shared with the host", name.to_string_lossy()));
        }
    }
    t[0] = crate::now_ns();

    if on(layer::ROOT) {
        empty_root()?;
    }
    t[1] = crate::now_ns();

    if on(layer::USER) {
        drop_capabilities()?;
    }
    if on(layer::RLIMIT) {
        limits(lim)?;
    }
    // Dropping capabilities resets both of these, so they come after it. Without the second, a worker that
    // seccomp kills goes to the system's crash handler, memory and all. RLIMIT_CORE = 0 does not prevent that
    // when core_pattern is a pipe, as with systemd.
    ok(unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) }, "pdeathsig")?;
    ok(unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0) }, "dumpable")?;
    t[2] = crate::now_ns();

    if on(layer::LANDLOCK) {
        landlock()?;
    }
    t[3] = crate::now_ns();

    if on(layer::CLEAN) {
        ok(unsafe { libc::close_range(0, 2, 0) }, "close_range")?;
    }
    if on(layer::RLIMIT) {
        rlimit(libc::RLIMIT_NOFILE, 0)?; // No new descriptor of any kind from here on.
    }
    if on(layer::SECCOMP) {
        seccomp()?; // Sets no_new_privs too.
    }
    t[4] = crate::now_ns();
    Ok(t)
}

fn environ() -> *const *const libc::c_char {
    unsafe extern "C" {
        static environ: *const *const libc::c_char;
    }
    unsafe { environ }
}

fn empty_root() -> Result<(), String> {
    // /proc is only a place that surely exists. The old tree is gone after the last step.
    let flags = libc::MS_RDONLY | libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC;
    unsafe {
        let opts = c"size=4k,nr_inodes=1,mode=0555";
        let (fs, dir) = (c"tmpfs".as_ptr(), c"/proc".as_ptr());
        ok(libc::mount(fs, dir, fs, flags, opts.as_ptr().cast()), "mount tmpfs")?;
        ok(libc::chdir(dir), "chdir")?;
        let dot = c".".as_ptr();
        ok(libc::syscall(libc::SYS_pivot_root, dot, dot) as i32, "pivot_root")?;
        ok(libc::umount2(dot, libc::MNT_DETACH), "umount old root")?;
        ok(libc::chdir(c"/".as_ptr()), "chdir /")
    }
}

fn drop_capabilities() -> Result<(), String> {
    #[repr(C)]
    struct Header(u32, i32);
    let head = Header(0x2008_0522, 0); // _LINUX_CAPABILITY_VERSION_3
    let none = [0u32; 6];
    unsafe {
        ok(libc::prctl(libc::PR_CAP_AMBIENT, libc::PR_CAP_AMBIENT_CLEAR_ALL, 0, 0, 0), "ambient")?;
        ok(libc::syscall(libc::SYS_capset, &head, none.as_ptr()) as i32, "capset")
    }
}

fn rlimit(what: libc::__rlimit_resource_t, max: u64) -> Result<(), String> {
    let r = libc::rlimit { rlim_cur: max, rlim_max: max };
    ok(unsafe { libc::setrlimit(what, &r) }, "setrlimit")
}

fn limits(l: &Limits) -> Result<(), String> {
    rlimit(libc::RLIMIT_AS, l.mem_bytes)?;
    rlimit(libc::RLIMIT_CPU, l.cpu_seconds)?; // Holds even if the host hangs.
    rlimit(libc::RLIMIT_NPROC, 0)?;
    rlimit(libc::RLIMIT_FSIZE, 0)?;
    rlimit(libc::RLIMIT_CORE, 0)?;
    rlimit(libc::RLIMIT_MEMLOCK, 0)?;
    rlimit(libc::RLIMIT_MSGQUEUE, 0)?;
    // Memory can never become executable, also without seccomp.
    let deny = libc::PR_MDWE_REFUSE_EXEC_GAIN;
    ok(unsafe { libc::prctl(libc::PR_SET_MDWE, deny as libc::c_ulong, 0, 0, 0) }, "mdwe")
}

/// No file access, no TCP, no signals or abstract sockets out of the sandbox. No exceptions are added.
/// Needs Linux 6.12. `HardRequirement` turns every missing feature into an error.
fn landlock() -> Result<(), String> {
    let abi = ABI::V6;
    let status = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(abi))
        .and_then(|r| r.handle_access(AccessNet::from_all(abi)))
        .and_then(|r| r.scope(Scope::from_all(abi)))
        .and_then(|r| r.create())
        .and_then(|r| r.restrict_self())
        .map_err(|e| format!("landlock: {e}"))?;
    match status.ruleset {
        RulesetStatus::FullyEnforced if status.no_new_privs => Ok(()),
        s => Err(format!("landlock: {s:?}")),
    }
}

/// Everything a running script needs. Any other call kills the process.
fn seccomp() -> Result<(), String> {
    use SeccompCmpArgLen::{Dword, Qword};
    use SeccompCmpOp::{Eq, MaskedEq};
    let arg = |i, len, op, v| SeccompCondition::new(i, len, op, v).unwrap();
    let when = |c: Vec<SeccompCondition>| vec![SeccompRule::new(c).unwrap()];
    let no_exec = || arg(2, Qword, MaskedEq(libc::PROT_EXEC as u64), 0);
    let anon = libc::MAP_ANONYMOUS as u64;

    let rules = [
        // Talk to the host, and to nothing else.
        (libc::SYS_read, when(vec![arg(0, Dword, Eq, proto::FD as u64)])),
        (libc::SYS_write, when(vec![arg(0, Dword, Eq, proto::FD as u64)])),
        // Memory: anonymous and never executable.
        (libc::SYS_mmap, when(vec![no_exec(), arg(3, Qword, MaskedEq(anon), anon)])),
        (libc::SYS_mprotect, when(vec![no_exec()])),
        (libc::SYS_munmap, vec![]),
        (libc::SYS_mremap, vec![]),
        (libc::SYS_madvise, vec![]),
        (libc::SYS_brk, vec![]),
        // Rust's hash maps, and the clock on machines where it needs a system call.
        (libc::SYS_getrandom, vec![]),
        (libc::SYS_clock_gettime, vec![]),
        (libc::SYS_futex, vec![]),
        (libc::SYS_exit_group, vec![]),
    ];
    let filter = SeccompFilter::new(
        rules.into_iter().collect(),
        SeccompAction::KillProcess,
        SeccompAction::Allow,
        std::env::consts::ARCH.try_into().map_err(|e| format!("seccomp: {e}"))?,
    );
    let program: BpfProgram =
        filter.and_then(|f| f.try_into()).map_err(|e| format!("seccomp: {e}"))?;
    // All threads: there is only one, and if that is ever wrong this covers or refuses the others.
    seccompiler::apply_filter_all_threads(&program).map_err(|e| format!("seccomp: {e}"))
}
