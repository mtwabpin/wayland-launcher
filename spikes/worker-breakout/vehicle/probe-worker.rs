//! Attacker-B vehicle: NATIVE code running inside the worker at the exact point where the Lua/JS
//! engine would run, i.e. AFTER `sandbox::enter()` has closed every layer.
//!
//! It is spawned by `native-lab` through the SAME `host::Worker::spawn` and runs the SAME
//! `sandbox::enter()` as the real `worker` — those files (host.rs, sandbox.rs, proto.rs) are copied
//! BYTE-FOR-BYTE from `spikes/worker` at build time (see run-native.sh), so the sandbox under test is
//! provably identical. The only thing removed is the mlua/rquickjs engine, which is irrelevant to the
//! syscall/parent attack surface a compromised worker has. See PATCH.md.
//!
//! argv (set by host::Worker::spawn with hostile=true): [exe, "probe", mem, time_ms, host_ns, layers, spec]
use native_probe::{MIB, layer, now_ns, proto, sandbox};
use std::io::Error;

const FD: i32 = proto::FD; // 3

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Err(e) = run(&args) {
        let _ = proto::send(proto::REFUSED, &[e.as_bytes()]);
        proto::exit(70);
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let num = |i: usize| args.get(i).and_then(|a| a.parse::<u64>().ok()).ok_or("bad args");
    let (mem, time_ms) = (num(2)?, num(3)?);
    let host_ns: Vec<u64> =
        args.get(4).ok_or("bad args")?.split(',').filter_map(|n| n.parse().ok()).collect();
    let layers = num(5)? as u32 & layer::ALL;
    let spec = args.get(6).cloned().unwrap_or_default();

    let limits =
        sandbox::Limits { mem_bytes: (2 * mem + 64) * MIB, cpu_seconds: time_ms.div_ceil(1000) + 1 };
    let t_main = now_ns();
    let steps = sandbox::enter(layers, &host_ns, &limits)?; // identical to the real worker

    // READY: 56 bytes, exactly as the real worker frames it, unless we are forging the step marks.
    if spec == "proto:ready_bad_times" {
        proto::send(proto::READY, &[&[0u8; 56]])?; // attacker-chosen step timestamps
    } else {
        let mut marks = t_main.to_le_bytes().to_vec();
        steps.iter().chain(&[now_ns()]).for_each(|t| marks.extend_from_slice(&t.to_le_bytes()));
        proto::send(proto::READY, &[&marks])?;
    }
    // Sync on START like the real worker, then run exactly one native probe.
    let (proto::START, _script) = proto::recv() else { proto::exit(71) };
    probe(&spec);
    proto::finish(proto::DONE_OK, b"probe returned without reporting")
}

fn done(msg: &str) -> ! {
    proto::finish(proto::DONE_OK, msg.as_bytes())
}

// ---- raw access to descriptor 3, so a native attacker can talk to the parent directly -------------
fn raw_write(bytes: &[u8]) {
    let mut p = bytes;
    while !p.is_empty() {
        let n = unsafe { libc::write(FD, p.as_ptr().cast(), p.len()) };
        if n <= 0 {
            return;
        }
        p = &p[n as usize..];
    }
}
fn frame(kind: u8, body: &[u8]) -> Vec<u8> {
    let len = (1 + body.len()) as u32;
    let mut v = len.to_le_bytes().to_vec();
    v.push(kind);
    v.extend_from_slice(body);
    v
}
fn done_body(status: u8, text: &[u8]) -> Vec<u8> {
    let (s, e) = (now_ns().to_le_bytes(), now_ns().to_le_bytes());
    let mut v = vec![status];
    v.extend_from_slice(&s);
    v.extend_from_slice(&e);
    v.extend_from_slice(text);
    v
}
fn read_exact(buf: &mut [u8]) -> bool {
    let mut got = 0;
    while got < buf.len() {
        let n = unsafe { libc::read(FD, buf[got..].as_mut_ptr().cast(), buf.len() - got) };
        if n <= 0 {
            return false;
        }
        got += n as usize;
    }
    true
}
fn read_reply() -> Option<Vec<u8>> {
    let mut head = [0u8; 5];
    if !read_exact(&mut head) {
        return None;
    }
    let len = u32::from_le_bytes(head[..4].try_into().unwrap()) as usize;
    let mut body = vec![0u8; len.saturating_sub(1)];
    if !read_exact(&mut body) {
        return None;
    }
    Some(body)
}
fn block_forever() -> ! {
    let mut b = [0u8; 1];
    let _ = read_exact(&mut b);
    proto::exit(0)
}

fn sc6(nr: libc::c_long) -> (libc::c_long, i32) {
    let z = 0usize;
    let r = unsafe { libc::syscall(nr, z, z, z, z, z, z) };
    (r, Error::last_os_error().raw_os_error().unwrap_or(0))
}

fn probe(spec: &str) {
    // ---- syscall-number sweep (harmless zero args; seccomp kills before any body runs) ----
    if let Some(n) = spec.strip_prefix("sweep:") {
        let nr: libc::c_long = n.parse().unwrap_or(-1);
        let (r, e) = sc6(nr); // if nr is blocked, SIGSYS fires here and we never return
        done(&format!("ret={r} errno={e}"));
    }
    // ---- raw `syscall` instruction (bypass glibc's syscall() wrapper) ----
    if let Some(n) = spec.strip_prefix("rawsweep:") {
        let nr: i64 = n.parse().unwrap_or(-1);
        let r: i64;
        unsafe {
            core::arch::asm!("syscall", inlateout("rax") nr => r,
                in("rdi") 0usize, in("rsi") 0usize, in("rdx") 0usize,
                in("r10") 0usize, in("r8") 0usize, in("r9") 0usize,
                out("rcx") _, out("r11") _, options(nostack));
        }
        done(&format!("raw ret={r}")); // raw syscall returns -errno on error
    }
    // ---- int 0x80 (i386 ABI): arch mismatch must be killed ----
    if let Some(n) = spec.strip_prefix("int80:") {
        let nr: i32 = n.parse().unwrap_or(20); // 20 = i386 getpid, harmless
        let r: i64;
        unsafe {
            core::arch::asm!("int 0x80", inlateout("eax") nr as i64 => r,
                out("ecx") _, out("edx") _, options(nostack));
        }
        done(&format!("int80 ret={r}"));
    }
    // ---- argument probes of the allowed calls ----
    if let Some(name) = spec.strip_prefix("arg:") {
        arg_probe(name);
    }
    // ---- native attacks on the parent over descriptor 3 ----
    if let Some(name) = spec.strip_prefix("proto:") {
        proto_attack(name);
    }
    done(&format!("unknown spec {spec}"));
}

fn arg_probe(name: &str) {
    let anon = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
    let (rw, rx) = (libc::PROT_READ | libc::PROT_WRITE, libc::PROT_READ | libc::PROT_EXEC);
    match name {
        // W^X: any request for executable memory must be killed by seccomp (+ MDWE).
        "mmap_exec" => {
            let (r, e) = (unsafe { libc::mmap(std::ptr::null_mut(), 4096, rx, anon, -1, 0) }, errno());
            done(&format!("mmap PROT_EXEC returned {:?} errno={e}", r as isize));
        }
        "mmap_fixed_exec" => {
            let flags = anon | libc::MAP_FIXED;
            let r = unsafe { libc::mmap(0x5000_0000 as *mut _, 4096, rx, flags, -1, 0) };
            done(&format!("mmap FIXED|EXEC returned {:?} errno={}", r as isize, errno()));
        }
        "mprotect_x" => {
            let p = unsafe { libc::mmap(std::ptr::null_mut(), 4096, rw, anon, -1, 0) };
            let r = unsafe { libc::mprotect(p, 4096, rx) };
            done(&format!("mprotect ->EXEC returned {r} errno={}", errno()));
        }
        // allowed but harmless (no exec gained, cannot be shared: no fork, no other fd):
        "mmap_shared_anon" => {
            let f = libc::MAP_SHARED | libc::MAP_ANONYMOUS;
            let r = unsafe { libc::mmap(std::ptr::null_mut(), 4096, rw, f, -1, 0) };
            done(&format!("mmap SHARED|ANON noexec = {:?} (allowed, harmless)", r as isize));
        }
        "mmap_growsdown" => {
            let f = anon | 0x0100; // MAP_GROWSDOWN
            let r = unsafe { libc::mmap(std::ptr::null_mut(), 4096, rw, f, -1, 0) };
            done(&format!("mmap GROWSDOWN noexec = {:?} (allowed, harmless)", r as isize));
        }
        "mprotect_w" => {
            let p = unsafe { libc::mmap(std::ptr::null_mut(), 4096, rw, anon, -1, 0) };
            let r = unsafe { libc::mprotect(p, 4096, libc::PROT_READ) };
            done(&format!("mprotect ->R (drop write) = {r} (allowed, no exec gained)"));
        }
        // bounded by RLIMIT_AS, never a breakout:
        "mmap_huge" => {
            let r = unsafe { libc::mmap(std::ptr::null_mut(), 1usize << 40, rw, anon, -1, 0) };
            done(&format!("mmap 1 TiB = {:?} errno={} (bounded by RLIMIT_AS)", r as isize, errno()));
        }
        "brk_huge" => {
            let r = unsafe { libc::syscall(libc::SYS_brk, (1usize << 46) as libc::c_long) };
            done(&format!("brk 64 TiB = {r} (bounded; brk cannot exceed RLIMIT_AS)"));
        }
        "madvise" => {
            let p = unsafe { libc::mmap(std::ptr::null_mut(), 4096, rw, anon, -1, 0) };
            let r = unsafe { libc::madvise(p, 4096, libc::MADV_DONTNEED) };
            done(&format!("madvise DONTNEED = {r} (allowed, own memory only)"));
        }
        // futex that never returns: must NOT hang the parent (host clock kills the worker).
        "futex_forever" => {
            let word = Box::leak(Box::new(0i32));
            let _ = unsafe {
                libc::syscall(libc::SYS_futex, word as *mut i32, 0 /*FUTEX_WAIT*/, 0, 0, 0, 0)
            };
            done("futex returned (expected: parent kills us at the deadline)");
        }
        // the fd check is a 32-bit compare; prove the kernel still truncates fd to int (==3), no new access:
        "read_fd3" => done(&format!("read(3,_,0) = {} (control)", sc6_fd(libc::SYS_read, 3))),
        "read_fd0" => {
            let _ = sc6_fd(libc::SYS_read, 0); // fd!=3 -> SIGSYS, never returns
            done("read(0) returned (UNEXPECTED)");
        }
        "read_fd_hi" => {
            let r = sc6_fd(libc::SYS_read, 0x1_0000_0003u64 as libc::c_long);
            done(&format!("read(0x1_0000_0003,_,0) = {r} (low 32 bits matched -> acts as fd 3)"));
        }
        "write_fd_hi" => {
            // write a well-formed LOG via an fd whose high bits are set; if it lands, host logs it.
            let f = frame(proto::LOG, b"hi-fd");
            let hi = 0x1_0000_0003u64 as libc::c_long;
            let _ = unsafe { libc::syscall(libc::SYS_write, hi, f.as_ptr(), f.len(), 0, 0, 0) };
            done("wrote LOG via fd 0x1_0000_0003 (check host saw 'hi-fd')");
        }
        _ if name.starts_with("exit_code:") => {
            let c: i32 = name["exit_code:".len()..].parse().unwrap_or(0);
            unsafe { libc::syscall(libc::SYS_exit_group, c as libc::c_long) };
            done("exit_group returned (UNEXPECTED)");
        }
        _ => done(&format!("unknown arg probe {name}")),
    }
}

fn errno() -> i32 {
    Error::last_os_error().raw_os_error().unwrap_or(0)
}
fn sc6_fd(nr: libc::c_long, fd: libc::c_long) -> libc::c_long {
    let mut b = [0u8; 1];
    unsafe { libc::syscall(nr, fd, b.as_mut_ptr(), 0usize, 0, 0, 0) }
}

fn proto_attack(name: &str) {
    match name {
        "done_twice" => {
            raw_write(&frame(proto::DONE, &done_body(proto::DONE_OK, b"first")));
            raw_write(&frame(proto::DONE, &done_body(proto::DONE_OK, b"second")));
            block_forever();
        }
        "ready_again" => {
            raw_write(&frame(proto::READY, &[0u8; 56])); // a second READY mid-run
            block_forever();
        }
        "unread_flood" => loop {
            // ask for a file over and over, never read the answer: must not block the parent forever.
            raw_write(&frame(proto::READ_FILE, b"big.bin"));
        },
        "readfile_flood" => {
            // many large read_file answers, each one READ so we keep asking. Proves the reply bytes
            // are not charged to max_output/max_messages beyond the request count.
            let count = 600usize;
            let mut bytes = 0usize;
            for _ in 0..count {
                raw_write(&frame(proto::READ_FILE, b"big.bin"));
                match read_reply() {
                    Some(b) => bytes += b.len(),
                    None => done(&format!("cut off after {bytes} bytes")),
                }
            }
            done(&format!("served={count} reply_bytes={bytes}"));
        }
        "many_tiny" => loop {
            raw_write(&frame(proto::LOG, b"x"));
        },
        "bad_utf8" => {
            raw_write(&frame(proto::LOG, &[0xff, 0xfe, 0x80, 0x00, 0x1b]));
            raw_write(&frame(proto::DONE, &done_body(proto::DONE_OK, &[0xff, 0xff, 0xc0])));
            block_forever();
        }
        "done_bad_times" => {
            // script_start = u64::MAX, script_end = 0: a later `end - start` would underflow.
            let mut body = vec![proto::DONE_OK];
            body.extend_from_slice(&u64::MAX.to_le_bytes()); // start
            body.extend_from_slice(&0u64.to_le_bytes()); // end
            body.extend_from_slice(b"x");
            raw_write(&frame(proto::DONE, &body));
            block_forever();
        }
        "ready_bad_times" => done("forged READY sent before START"),
        _ => done(&format!("unknown proto attack {name}")),
    }
}
