//! Authoritative check: rebuild the EXACT seccomp filter from spikes/worker/src/sandbox.rs,
//! then BPF-simulate it for every syscall number with zero args, arch = x86_64, and print which
//! numbers the filter lets through (ALLOW) vs kills. No worker, no harness in the loop.
use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule,
};

const FD: i32 = 3;

// ---- copied verbatim from sandbox.rs seccomp(), only returning the BpfProgram ----
fn build() -> BpfProgram {
    use SeccompCmpArgLen::{Dword, Qword};
    use SeccompCmpOp::{Eq, MaskedEq};
    let arg = |i, len, op, v| SeccompCondition::new(i, len, op, v).unwrap();
    let when = |c: Vec<SeccompCondition>| vec![SeccompRule::new(c).unwrap()];
    let no_exec = || arg(2, Qword, MaskedEq(libc::PROT_EXEC as u64), 0);
    let anon = libc::MAP_ANONYMOUS as u64;
    let rules = [
        (libc::SYS_read, when(vec![arg(0, Dword, Eq, FD as u64)])),
        (libc::SYS_write, when(vec![arg(0, Dword, Eq, FD as u64)])),
        (libc::SYS_mmap, when(vec![no_exec(), arg(3, Qword, MaskedEq(anon), anon)])),
        (libc::SYS_mprotect, when(vec![no_exec()])),
        (libc::SYS_munmap, vec![]),
        (libc::SYS_mremap, vec![]),
        (libc::SYS_madvise, vec![]),
        (libc::SYS_brk, vec![]),
        (libc::SYS_getrandom, vec![]),
        (libc::SYS_clock_gettime, vec![]),
        (libc::SYS_futex, vec![]),
        (libc::SYS_exit_group, vec![]),
    ];
    let filter = SeccompFilter::new(
        rules.into_iter().collect(),
        SeccompAction::KillProcess,
        SeccompAction::Allow,
        std::env::consts::ARCH.try_into().unwrap(),
    );
    filter.and_then(|f| f.try_into()).unwrap()
}

// minimal classic-BPF interpreter over a seccomp_data buffer
fn run_bpf(prog: &[seccompiler::sock_filter], data: &[u8]) -> u32 {
    let ld = |off: u32| -> u32 {
        let o = off as usize;
        u32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]])
    };
    let (mut pc, mut a): (usize, u32) = (0, 0);
    loop {
        let ins = &prog[pc];
        let (code, k) = (ins.code as u32, ins.k);
        match code {
            // BPF_LD|BPF_W|BPF_ABS
            0x20 => a = ld(k),
            // BPF_ALU|BPF_AND|BPF_K
            0x54 => a &= k,
            // BPF_JMP|BPF_JEQ|BPF_K
            0x15 => {
                pc += 1 + if a == k { ins.jt as usize } else { ins.jf as usize };
                continue;
            }
            // BPF_JMP|BPF_JGT|BPF_K
            0x25 => {
                pc += 1 + if a > k { ins.jt as usize } else { ins.jf as usize };
                continue;
            }
            // BPF_JMP|BPF_JGE|BPF_K
            0x35 => {
                pc += 1 + if a >= k { ins.jt as usize } else { ins.jf as usize };
                continue;
            }
            // BPF_JMP|BPF_JA
            0x05 => {
                pc += 1 + k as usize;
                continue;
            }
            // BPF_RET|BPF_K
            0x06 => return k,
            other => panic!("unhandled BPF opcode {other:#x} at pc {pc}"),
        }
        pc += 1;
    }
}

fn seccomp_data(nr: i32, arch: u32) -> Vec<u8> {
    let mut d = vec![0u8; 64];
    d[0..4].copy_from_slice(&(nr as u32).to_le_bytes()); // nr
    d[4..8].copy_from_slice(&arch.to_le_bytes()); // arch
    d // instruction_pointer + 6 args all zero
}

fn main() {
    let prog = build();
    let allow = libc::SECCOMP_RET_ALLOW;
    let kill = libc::SECCOMP_RET_KILL_PROCESS;
    let x86_64 = 0xC000003E_u32; // AUDIT_ARCH_X86_64
    println!("filter has {} BPF instructions", prog.len());
    let mut allowed = Vec::new();
    for nr in 0..=512i32 {
        let r = run_bpf(&prog, &seccomp_data(nr, x86_64));
        if r & 0xffff0000 == allow & 0xffff0000 || r == allow {
            allowed.push(nr);
        } else if r != kill && (r & 0x7fff0000) != (kill & 0x7fff0000) {
            println!("  nr {nr}: unusual action {r:#x}");
        }
    }
    println!("ALLOW (zero args, x86_64) for nr in 0..=512: {allowed:?}");
    // also dump the raw action value for the suspicious numbers
    for nr in [334, 335, 336, 337, 318, 10] {
        let r = run_bpf(&prog, &seccomp_data(nr, x86_64));
        println!("  nr {nr}: action = {r:#010x}");
    }
}
