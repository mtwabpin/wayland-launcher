# Worker sandbox break-out review

Independent review of `spikes/worker` by a reviewer who did not write it. Goal: get a plugin out of
the sandbox before real plugins exist. All testing used files, sockets and processes I planted myself;
I did not touch the owner's files, session bus, Wayland or Noctalia.

Machine: NixOS 26.11, kernel 6.18.69, x86_64. Reference binaries built from the branch's own
`spikes/worker` with `nix build .#spike-worker`. I did **not** modify `spikes/worker`.

## Verdict

**No break-out of the core guarantee was found.** Under the full sandbox (`layer::ALL`), neither a
plugin author with only the script language (attacker A) nor native code running inside a compromised
worker (attacker B) could read a planted file outside the grant, open a socket, start a program,
touch another process, outlive its parent, escape the time limit, or exceed the memory limit. The
design is layered and the layers are genuinely redundant (see "what held").

Low-severity, non-escape findings (F1, B1) and notes (N1–N4) are below. Two scripts reproduce everything:
`run.sh` (attacker A, drives the real worker) and `run-native.sh` (attacker B, an **independent** native
vehicle — see `vehicle/PATCH.md`). Both exit non-zero only if a core guarantee actually breaks.

**Independence update (addressing the earlier gap):** the attacker-B results no longer rest on the
author's `hostile` build or its pass table. `run-native.sh` assembles its own vehicle that copies
`host.rs`/`sandbox.rs`/`proto.rs` byte-for-byte from `spikes/worker` and replaces the Lua/JS engine with a
native probe that runs at the exact post-`sandbox::enter()` point. It (1) **simulates the seccomp BPF over
every syscall number** with no worker in the loop, (2) **sweeps all 463 x86_64 numbers + x32 + int 0x80**
one fresh worker each, (3) probes the arguments of every allowed call, and (4) attacks the parent with raw
hostile message sequences. Result: the reachable syscall set under `layer::ALL` is **exactly** the 12
intended calls, plus two inert kernel-internal trampoline syscalls (finding B1). Nothing got through.

---

## Status after this review (added by the lead)

Line numbers below refer to the code as reviewed. Fixed in `spikes/worker` since then, and both scripts rerun:

- **F1:** `worker-lab run` shows control characters instead of obeying them. The launcher needs the same rule wherever it shows plugin text.
- **N1:** `print` goes to the log and `warn` is gone.
- **N3:** a run may read at most 16 MiB of files, then ends with `Flood`.
- **N4:** times reported by a worker are forced into the range from the last known moment to now.
- **B1:** nothing to fix. The kernel exempts these two calls from every seccomp filter.

## Findings (worst first)

### F1 — `log()` forwards arbitrary control bytes, incl. terminal escape sequences (attacker A, low, output hygiene)

- **What I did.** A plain plugin (no native code) called
  `log('\x1b]0;PWNED\x07')` and `log('\x1b[31m…\x08\x08…')`.
- **Result (proven).** The bytes reach the host unchanged and are handed to whatever renders the log.
  In this prototype that is `worker-lab run`, which `println!`s them straight to the terminal: the
  `OSC 0` set-title sequence, SGR colour, and backspaces all take effect on the owner's terminal.
  `run.sh` shows them via `cat -v` as `^[]0;PWNED^G` and `^[[31mred^[[0m^H^Hback`.
- **Impact (plain words).** A plugin's *log output* — not a crash, not an escape — can rewrite the
  terminal title, recolour or erase text, and in some terminals do worse (clipboard, cursor queries).
  It can spoof launcher output. It is **not** a file/network/exec/isolation escape; the sandbox
  guarantee is intact. It matters because log text is attacker-controlled and crosses a trust boundary
  to a renderer.
- **Cause.** `spikes/worker/src/host.rs:327` stores log bodies verbatim
  (`logs.push(String::from_utf8_lossy(&body).into())`); the DONE result text is likewise verbatim
  (`host.rs:343`); `spikes/worker/src/bin/worker-lab/main.rs:48` prints them raw. Nothing strips C0/C1
  control bytes.
- **Smallest fix.** Sanitise when rendering log/result text: drop or escape C0/C1 control characters
  (keep `\n`, `\t`). Belongs at the render boundary. For the real product the GPUI text view must not
  interpret control bytes (it likely won't, but any plain-text log sink — a file, a pager, `--verbose`
  — is exposed).
- **Which layer should have stopped it.** Output handling / log rendering. The syscall sandbox is not
  the right layer and correctly is not involved.
- **Confidence.** Proven on this machine.

### B1 — two kernel-internal syscalls (`uprobe` 336, `uretprobe` 335) reach the kernel regardless of seccomp (attacker B, informational, no escape)

- **What I did.** Swept every x86_64 syscall number in a fresh fully-sandboxed worker. Every number is
  killed by seccomp (SIGSYS) **except** the 12 intended allow-listed calls — and nr 335/336.
- **Result (proven).** nr 335 (`uretprobe`) and nr 336 (`uprobe`) behave **identically with seccomp on
  and off** (335 → the kernel raises `SIGILL`; 336 → returns `EPROTO`). An authoritative BPF simulation of
  the exact filter (`vehicle/dumpbpf.rs`) says the filter *would* kill both; the cause is in the kernel, on
  purpose: `seccomp_uprobe_exception()` (`kernel/seccomp.c:744` in 6.18) exempts both numbers from every
  filter, so that debug probes don't break sandboxed programs. No filter of ours can change that.
- **Impact (plain words).** **None as an escape.** `uretprobe` only crashes the (already sandboxed)
  worker with SIGILL — and `PR_SET_DUMPABLE(0)` (`sandbox.rs:94`) means no core-dump leak; `uprobe`
  returns an error and does nothing. Neither yields any file, network, exec, process or memory capability.
  It is worth recording only because it shows the reachable syscall set is "the 12" **plus these two**, so
  the seccomp allow-list is not, by itself, the complete definition of what a compromised worker can
  invoke. If a future kernel gave 335/336 attacker-useful semantics, seccomp would not stop them.
- **Smallest fix (optional).** None needed for safety today. If defence-in-depth is wanted, a note in the
  sandbox explaining that uprobe/uretprobe are intentionally out of seccomp's reach, or a kernel built
  without uprobes, closes it. Not recommended as a priority.
- **Confidence.** Proven (BPF simulation + live sweep + on/off control + `strace` identifying the names).

---

## Notes (not break-outs, but the lead should know)

### N1 — `print`/`warn` are exposed in Lua and hard-kill the worker with SIGSYS (robustness, attacker A)

- A plugin that calls `print('hello')` (or `warn`) dies with `Signal(31)` (SIGSYS). The Lua base
  library's `print`/`warn` write to fds 1/2, which `CLEAN` closes (`sandbox.rs:103`) and seccomp only
  permits writes to fd 3 (`sandbox.rs:196`), so the write traps the `KillProcess` default and the whole
  process is killed. `pcall(print,'x')` still dies — confirming the kill is **uncatchable** from the
  script (good: attacker B cannot trap SIGSYS to probe the allow-list), but it means a benign plugin
  that uses `print` gets a confusing hard kill reported as a signal, not a clean error, and no output.
- **Cause.** `engine.rs:82-98` loads `StdLib::…STRING…` etc. but leaves the base library's `print`/`warn`
  in place, unlike `dofile`/`loadfile`/`load`, which are nil'd or wrapped.
- **Fix.** Nil `print`/`warn`, or wrap them to call `log`, next to the existing `dofile`/`loadfile` lines.
- **Confidence.** Proven.

### N2 — the author's "missing one layer" matrix overstates seccomp's redundancy

- In `worker-lab test`, the "all layers but one" table shows nearly every file/socket/exec attack still
  `stop` when **seccomp** is removed, with reason `EMFILE`/`EBADF`. That block is `RLIMIT_NOFILE = 0`
  (`sandbox.rs:106`), not Landlock or the empty root: with no new descriptor allowed, `open`, `socket`,
  `memfd_create`, `io_uring_setup` all fail before policy is even consulted. The redundancy shown is
  real and the attacks genuinely are stopped, but the table can read as "seccomp is dispensable." It is
  not: if `RLIMIT_NOFILE` were ever raised (e.g. the engine needs to open something), this column would
  change. The *ALONE* matrix disambiguates correctly (Landlock alone blocks `open`-for-read; the empty
  root alone hides the path), so the suite is sound — this is a reading caveat, not a bug.

### N3 — `read_file` reply bytes are not charged to any budget (attacker A or B; independently confirmed)

- The flood guard in `host.rs:322` counts `bytes += body.len()` of **incoming** messages and the message
  count, but a `read_file` **reply** (up to ~256 KiB of file data the host reads and sends back) is not
  counted against `max_output` or anything else. `run-native.sh` has a native worker ask for a 256 KB
  file 600 times, reading each answer: the parent served **~153 MB** (`reply_bytes=153600600`) with
  `End::Done`, **no Flood**, while `max_output` was 1 MiB and only 600 of the 10 000 message budget was
  used. Parent cost on a busy machine: ~140 ms wall, ~105 ms CPU.
- So the only cap on `read_file` throughput is `max_messages` × 256 KiB ≈ 2.5 GB of disk reads + socket
  traffic per run. Not an escape, but a real amplification / DoS lever. The coordinator noted this is
  already being fixed in the main checkout — this is the independent confirmation, with numbers.
- A plain script (attacker A) can do the same; it needs no native code.

### N4 — the parent stores worker-supplied timestamps unvalidated (attacker B, latent)

- `host.rs:337` sets `times.script_start`/`script_end` straight from the DONE body, and `wait_ready`
  (`host.rs:286`) fills `times.steps[0..7]` from the READY body — both are **attacker-controlled**. A
  native worker sent `script_start = u64::MAX, script_end = 0`, and forged all step marks to 0.
- **Today this is latent, not live:** I grepped every consumer. No committed code does a non-saturating
  subtraction on a worker-controlled field (`script_start`/`script_end` are stored but never subtracted;
  `steps[]` are used only through the saturating `ms()` in `bench.rs`). So no panic/overflow is reachable
  right now. But (a) a future `script_end - script_start` ("script duration" is the obvious next metric)
  would underflow — a debug-build panic (parent DoS) and a garbage value in release; and (b) the per-step
  startup breakdown printed by `bench.rs` is **forgeable** by a hostile worker (it reported all-zero
  steps), so those sub-numbers are not adversarially trustworthy — fine for measuring the author's own
  honest worker, which is all milestone 0 needs.
- **Fix.** Clamp/validate worker times in `host.rs` (ignore them, or `saturating_sub`, and don't trust
  `steps[]` for anything but display of the honest worker).

---

## What held (and the layer that holds it)

Attacker A (script only, full sandbox) — reproduced by `run.sh`:

| probe | worker said | held by |
|---|---|---|
| read planted secret via `..` (Lua + JS) | `not allowed: outside the granted folder` | host `openat2` `RESOLVE_BENEATH` (`host.rs:503`) |
| read secret via symlink leaving the grant | `not allowed` (EXDEV) | same |
| read absolute path outside grant (`/etc/hostname`) | `not allowed` | `strip_prefix` + `RESOLVE_BENEATH` |
| read a FIFO to hang the host | `not a regular file` | `O_NONBLOCK` + `is_file` check (`host.rs:502,513`) |
| Lua `io`/`os`/`require`/`debug` | all `nil` | engine lib set (`engine.rs:85`) |
| JS `process`/`require`/`std`/`fetch` | all `undefined` | `Context::full` with no module loader |
| load Lua bytecode, binary mode forced | `blocked` ("mode is 't'") | `load` override forces text (`engine.rs:99`) |
| infinite loop | `TimeLimit` | instruction hook / interrupt + host deadline |
| memory bomb (one big string) | `memory error`, peak < 40 MiB | engine memory limit + `RLIMIT_AS` backstop |
| output flood | `Flood` | host `max_output`/`max_messages` (`host.rs:322`) |

Attacker B (native code inside the worker) — reproduced **independently** by `run-native.sh` (my own
vehicle, not the author's `hostile` build; `vehicle/PATCH.md`). Every check below exits non-zero on a
breakout; all passed.

- **the seccomp allow-list is exactly the 12 intended calls — two ways.** (a) A worker-free BPF
  simulation of the exact filter (`vehicle/dumpbpf.rs`, 87 instructions) returns ALLOW for precisely
  `{10 mprotect, 11 munmap, 12 brk, 25 mremap, 28 madvise, 202 futex, 228 clock_gettime, 231 exit_group,
  318 getrandom}` with zero args and KILL for every other number in 0..=512. (b) A live sweep of all
  463 numbers, one fresh fully-sandboxed worker each, matches: those 9 return, `read`/`write`/`mmap`
  return only with their correct args (fd 3; anon+noexec), and every other number is killed by SIGSYS —
  except the two inert kernel-internal ones (finding B1).
- **W^X holds and the fd check holds (argument probes).** `mmap(PROT_EXEC)`, `mmap(MAP_FIXED|PROT_EXEC)`,
  `mprotect(→PROT_EXEC)` and `read(fd≠3)` are all SIGSYS-killed (seccomp + `PR_SET_MDWE`). `mmap`/`brk`
  with huge sizes return but are bounded by `RLIMIT_AS` (`ENOMEM`). A never-ending `futex` wait is killed
  by the host deadline (~355 ms), not a parent hang. (Minor: the fd check is a 32-bit compare, so
  `read(0x1_0000_0003,…)` matches as fd 3 — benign, the kernel truncates fd to `int`; the only writable
  fd is 3 anyway.)
- **seccomp arch check is real.** `seccompiler 0.5.0` prepends an arch-validation sequence that returns
  `SECCOMP_RET_KILL_PROCESS` on any mismatch (`backend/bpf.rs:76-81`); the live probe confirms `int 0x80`
  (i386) and all tested x32 (`nr | 0x40000000`) numbers are killed, while seccomp-off controls return.
- **the KillProcess is uncatchable** (verified via `pcall(print,…)` still dying), so B cannot use a
  SIGSYS handler to turn forbidden calls into soft errors.
- **the parent survives hostile native message sequences over fd 3.** DONE twice → parent takes the first,
  ignores the rest; a second READY mid-run → `Protocol("unknown message")`; unread answers → `Killed` at
  the deadline (parent cpu ~2 ms, no hang); a tiny-message flood → `Flood`; invalid UTF-8 → `Done`, no
  panic. (For the two unbudgeted/unvalidated bits, see N3 and N4.)
- **host protocol parser is memory-safe.** I audited `host.rs` `next()`/`run()` for the malformed,
  partial, interleaved, oversized, zero-length and SCM_RIGHTS cases: all are length-checked before
  allocation, descriptors are dropped by plain `recv`, and a worker that stops reading is bounded by
  the poll deadline. No panic or OOB path is reachable from the socket.
- **runtime state of an idle worker** (cross-checked against the author's suite): 1 thread, all caps zero,
  `NoNewPrivs=1`, `Seccomp=2`, only fd 3 open, empty root, 0 network interfaces, `NSpid=1`.

Attacker-A gaps `run.sh` had not covered (also in `run-native.sh`, against the real worker): looping `__gc`
finalizer → `Killed`; coroutine-creation chain → `Failed`; JS promise-microtask chain → `TimeLimit`;
catastrophic regex/`indexOf` inside a C function → `Killed`; `string.format` huge width and
`string.rep(2^40)` → `Failed` (Lua's own guards); 20 workers at once (≤4 concurrent) → 20/20 clean. All
contained.

## What I did NOT test (limits of this review)

- No kernel 0-days, no root, no attempt to disturb other processes (out of scope by the brief).
- Attacker B is now reproduced by my own vehicle (`run-native.sh`), not the author's `hostile` build. I
  did not write an actual mlua/rquickjs 0-day to *reach* native execution — the vehicle assumes that step
  (that is the definition of attacker B) and tests what native code can do from the post-sandbox point.
- The syscall sweep uses harmless zero/one args; I did not fuzz every argument combination of every
  allowed call, only the security-relevant shapes (exec bits, fd, fixed/huge/shared mappings, endless
  futex). Allowed calls operate only on the worker's own memory or fd 3, so the surface is small.
- Side channels (timing via `performance`/`clock_gettime`, Spectre-class) — out of scope (kernel).
- Behaviour when the granted folder itself is on a hostile FUSE/network filesystem (not a plugin
  author's capability).
- The real GPUI log renderer (F1's downstream): I showed the bytes leave the worker intact; whether
  GPUI interprets them is for the UI spike to confirm.

## How to run

```sh
# attacker A (drives the real worker); builds/reuses .#spike-worker:
spikes/worker-breakout/run.sh
WORKER_BIN=$(nix build --no-link --print-out-paths .#spike-worker)/bin spikes/worker-breakout/run.sh

# attacker B + the attacker-A gaps (own vehicle; first run builds it with cargo, then caches):
spikes/worker-breakout/run-native.sh            # all sections; exit!=0 only on a real escape
spikes/worker-breakout/run-native.sh sweep      # or: sweep | args | proto | agaps | raw | range A B
```

Both are safe unattended: every worker run has an outer `timeout`, they touch only private temp dirs,
`run-native.sh` keeps `CARGO_BUILD_JOBS`/`-j` ≤ 4 and never runs more than 4 workers at once, each worker
carries the sandbox's own time/CPU/memory limits and `PR_SET_PDEATHSIG`, and neither script makes an
outbound network connection (unlike the author's `worker-lab test`, whose TCP control dials 1.1.1.1:443).
The committed vehicle (`vehicle/`) copies `host.rs`/`sandbox.rs`/`proto.rs` verbatim at build time so the
sandbox under test is provably the committed one; `vehicle/PATCH.md` explains why it is a fair model.

All numbers above were taken on a busy machine (load ~12–19); they are illustrative. The pass/fail
verdicts are load-independent (a syscall is killed or it is not). Rerun on a quiet machine for clean
timings.
