//! The worker's side of the sandbox. `enter` runs before the worker has seen any script.
//!
//! The host has already created the namespaces with clone(), which is the only cheap way into a new
//! process namespace, and has switched core dumps off. Everything here is checked: a layer that is
//! missing means the worker leaves.
//!
//! Order matters:
//! 1. Check that we are alone: one thread (Landlock and seccomp bind one thread) and new namespaces.
//! 2. Empty root, while we still hold CAP_SYS_ADMIN in our own user namespace. Landlock forbids mounts.
//! 3. Drop capabilities, set limits.
//! 4. Landlock, which needs a descriptor and system calls that seccomp then forbids. It also sets no_new_privs: without that, the kernel
//!    takes neither this nor step 5 from a process that has no capabilities.
//! 5. Close the last descriptors, then seccomp as the final step.
use landlock::{ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, Ruleset, RulesetAttr, RulesetStatus, Scope};
use launcher_wire as wire;
use seccompiler::{BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter, SeccompRule};
use std::ffi::{c_char, c_ulong};
use std::io::Error;
use std::os::unix::fs::MetadataExt;
use std::ptr::null;

fn ok(rc: libc::c_int, what: &str) -> Result<(), String> {
    if rc < 0 { Err(format!("{what}: {}", Error::last_os_error())) } else { Ok(()) }
}

/// The kernel writes no core dump of this process and starts no crash handler for it (prctl(2), core(5)). This comes before everything
/// else, because the limit alone isn't enough where it is 0.
pub fn undumpable() -> Result<(), String> {
    // SAFETY: this option takes a number, and no address (PR_SET_DUMPABLE(2const)).
    ok(unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0 as c_ulong) }, "dumpable")
}

/// `host` holds the launcher's own namespaces: every one of ours must differ. Any error means that the worker must leave.
pub fn enter(host: &[u64], mem_bytes: u64) -> Result<(), String> {
    // SAFETY: nobody here owns a descriptor from 4 on. The launcher hands over only `wire::FD`, and what this process has opened since is
    // closed again.
    ok(unsafe { libc::close_range(4, u32::MAX, 0) }, "close_range")?;
    // SAFETY: environ(7) is a list that ends with a null pointer, so there is at least that one to read. Only clearenv(3) would leave no
    // list at all, and nothing here calls it.
    if unsafe { !(*environ()).is_null() } {
        return Err("the environment is not empty".into());
    }
    let mut core = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: the call writes one `rlimit`, and `core` is one.
    ok(unsafe { libc::getrlimit(libc::RLIMIT_CORE, &mut core) }, "getrlimit")?;
    // 1 stops every dump, 0 only those that become a file. For the others see `undumpable`.
    if core.rlim_cur != core.rlim_max || core.rlim_max > 1 {
        return Err("core dumps are not switched off".into());
    }
    // A new, empty key ring instead of the session's.
    // SAFETY: the call wants a name or null, and null means a ring without a name (KEYCTL_JOIN_SESSION_KEYRING(2const)).
    ok(unsafe { libc::syscall(libc::SYS_keyctl, libc::KEYCTL_JOIN_SESSION_KEYRING, null::<c_char>()) } as i32, "key ring")?;
    // Two links plus one per thread.
    if std::fs::metadata("/proc/self/task").map_err(|e| format!("/proc/self/task: {e}"))?.nlink() != 3 {
        return Err("more than one thread is running".into());
    }
    for (i, mine) in wire::namespace_ids()?.iter().enumerate() {
        if host.get(i).is_none_or(|h| h == mine) {
            return Err(format!("the {} namespace is shared with the launcher", wire::NAMESPACES[i]));
        }
    }

    empty_root()?;
    drop_capabilities()?;
    limits(mem_bytes)?;
    // Dropping capabilities resets both of these, so they come after it. Without the second, other programs of the user could look
    // into the worker, and a worker that seccomp kills would leave its memory with the system's crash handler.
    // SAFETY: this option takes a number, and no address (PR_SET_PDEATHSIG(2const)).
    ok(unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as c_ulong) }, "pdeathsig")?;
    undumpable()?;
    landlock()?;
    // SAFETY: these three have no owner that would close them again: the standard library only knows their numbers. Only a panic would
    // still write there, and finds it closed. No other file can get one of the numbers, because the next line allows no new descriptor.
    ok(unsafe { libc::close_range(0, 2, 0) }, "close_range")?;
    rlimit(libc::RLIMIT_NOFILE, 0)?; // No new descriptor of any kind from here on.
    seccomp() // Sets no_new_privs too.
}

fn environ() -> *const *const libc::c_char {
    // SAFETY: environ(7) declares it like this: `char **environ`. Here it is only read.
    unsafe extern "C" {
        static environ: *const *const libc::c_char;
    }
    // SAFETY: libc has set it before `main`. Only another thread could change it at this moment, and there is none.
    unsafe { environ }
}

fn empty_root() -> Result<(), String> {
    // /proc is only a place that surely exists. The old tree is gone after the last step.
    let flags = libc::MS_RDONLY | libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC;
    // SAFETY: every address is that of a C string in this program, which is always there. For tmpfs the last one, the options, is a string
    // too (mount(2)).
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
    let zero: c_ulong = 0; // prctl reads its numbers in this width.
    // SAFETY: the first call takes numbers only. The second reads two structs that are laid out as capget(2) says: a version and a process,
    // then for this version twice three numbers of 32 bits. The kernel would write to the first only if it didn't know the version.
    unsafe {
        ok(libc::prctl(libc::PR_CAP_AMBIENT, libc::PR_CAP_AMBIENT_CLEAR_ALL as c_ulong, zero, zero, zero), "ambient")?;
        ok(libc::syscall(libc::SYS_capset, &head, none.as_ptr()) as i32, "capset")
    }
}

fn rlimit(what: libc::__rlimit_resource_t, max: u64) -> Result<(), String> {
    let r = libc::rlimit { rlim_cur: max, rlim_max: max };
    // SAFETY: the call reads one `rlimit`, and `r` is one.
    ok(unsafe { libc::setrlimit(what, &r) }, "setrlimit")
}

fn limits(mem_bytes: u64) -> Result<(), String> {
    rlimit(libc::RLIMIT_AS, mem_bytes)?;
    // Only for a host that hangs, which otherwise ends the worker after seconds. A page may stay open for long.
    rlimit(libc::RLIMIT_CPU, 3600)?;
    rlimit(libc::RLIMIT_NPROC, 0)?;
    rlimit(libc::RLIMIT_FSIZE, 0)?;
    rlimit(libc::RLIMIT_MEMLOCK, 0)?;
    rlimit(libc::RLIMIT_MSGQUEUE, 0)?;
    // Memory can never become executable, also without seccomp.
    let (deny, zero) = (libc::PR_MDWE_REFUSE_EXEC_GAIN as c_ulong, 0 as c_ulong);
    // SAFETY: this option takes numbers, and no address (PR_SET_MDWE(2const)).
    ok(unsafe { libc::prctl(libc::PR_SET_MDWE, deny, zero, zero, zero) }, "mdwe")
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
        (libc::SYS_read, when(vec![arg(0, Dword, Eq, wire::FD as u64)])),
        (libc::SYS_write, when(vec![arg(0, Dword, Eq, wire::FD as u64)])),
        // Memory: anonymous and never executable.
        (libc::SYS_mmap, when(vec![no_exec(), arg(3, Qword, MaskedEq(anon), anon)])),
        (libc::SYS_mprotect, when(vec![no_exec()])),
        (libc::SYS_munmap, vec![]),
        (libc::SYS_mremap, vec![]),
        (libc::SYS_madvise, vec![]),
        (libc::SYS_brk, vec![]),
        // Rust's hash maps.
        (libc::SYS_getrandom, vec![]),
        // The time. Both are system calls only on a computer without the fast clock, for example with `hpet`: Rust asks with the first,
        // QuickJS with the second (`Date.now()`). They only read, and take neither a path nor a descriptor.
        (libc::SYS_clock_gettime, vec![]),
        (libc::SYS_gettimeofday, vec![]),
        (libc::SYS_futex, vec![]),
        (libc::SYS_exit_group, vec![]),
    ];
    let filter = SeccompFilter::new(
        rules.into_iter().collect(),
        SeccompAction::KillProcess,
        SeccompAction::Allow,
        std::env::consts::ARCH.try_into().map_err(|e| format!("seccomp: {e}"))?,
    );
    let program: BpfProgram = filter.and_then(|f| f.try_into()).map_err(|e| format!("seccomp: {e}"))?;
    // All threads: there is only one, and if that is ever wrong this covers or refuses the others.
    seccompiler::apply_filter_all_threads(&program).map_err(|e| format!("seccomp: {e}"))
}
