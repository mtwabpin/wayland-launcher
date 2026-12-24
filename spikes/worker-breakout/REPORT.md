# Worker sandbox break-out review

Independent review of `spikes/worker` by a reviewer who did not write it. Goal: get a plugin out of
the sandbox before real plugins exist. All testing used files, sockets and processes I planted myself;
I did not touch the owner's files, session bus, Wayland or Noctalia.

Machine: NixOS 26.11, kernel 6.18.69, x86_64. Reference binaries built from the branch's own
`spikes/worker` with `nix build .#worker`. I did **not** modify `spikes/worker`.

## Verdict

**No break-out of the core guarantee was found.** Under the full sandbox (`layer::ALL`), neither a
plugin author with only the script language (attacker A) nor native code running inside a compromised
worker (attacker B) could read a planted file outside the grant, open a socket, start a program,
touch another process, outlive its parent, escape the time limit, or exceed the memory limit. The
design is layered and the layers are genuinely redundant (see "what held").

One real but **low-severity, non-escape** finding (F1) and two notes (N1, N2) are below. `run.sh`
reproduces F1 with a control and then shows every core guarantee holding, each with its own control,
in a few seconds. It exits non-zero only if a core guarantee ever breaks.

---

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

Attacker B (native code inside the worker) — I re-ran the author's `worker-lab test` and checked the
mechanisms rather than trusting its table. All 35 attacks × {lua, js} are `stop` under `ALL`; the
controls (layers off) do get through, so the passes are meaningful. I independently confirmed:

- **seccomp arch check is real.** `seccompiler 0.5.0` prepends an arch-validation sequence that returns
  `SECCOMP_RET_KILL_PROCESS` on any mismatch (`backend/bpf.rs:76-81`), so `int 0x80` (i386) and x32
  syscall numbers are killed — the `int80` "stop" is not luck.
- **the allow-list is tight.** Only `read`/`write` **restricted to fd 3**, anonymous non-exec
  `mmap`/`mprotect` (W^X also enforced by `PR_SET_MDWE`), `munmap`/`mremap`/`madvise`/`brk`,
  `getrandom`/`clock_gettime`/`futex`/`exit_group`. A compromised worker is confined to its own memory
  plus the fd-3 protocol. Everything else (`open`, `socket`, `clone`, `execve`, `ptrace`, `keyctl`,
  `sendmsg`, `pidfd_*`, `io_uring_setup`, …) hits the `KillProcess` default.
- **the KillProcess is uncatchable** (verified via `pcall(print,…)` still dying), so B cannot use a
  SIGSYS handler to turn forbidden calls into soft errors.
- **runtime state of an idle worker** (from the suite): 1 thread, all caps zero, `NoNewPrivs=1`,
  `Seccomp=2`, only fd 3 open, empty root (0 entries), 0 network interfaces, `NSpid=1`.
- **host protocol parser is memory-safe.** I audited `host.rs` `next()`/`run()` for the malformed,
  partial, interleaved, oversized, zero-length and SCM_RIGHTS cases: all are length-checked before
  allocation, descriptors are dropped by plain `recv`, and a worker that stops reading is bounded by
  the poll deadline. No panic or OOB path is reachable from the socket.

## What I did NOT test (limits of this review)

- No kernel 0-days, no root, no attempt to disturb other processes (out of scope by the brief).
- I used the author's `hostile` build as the vehicle for "native code inside the worker" (attacker B)
  rather than writing a fresh engine exploit; I treated its results as data and checked the mechanisms
  independently, but I did not build a second, independent native-injection harness.
- Side channels (timing via `performance`/`clock_gettime`, Spectre-class) — out of scope (kernel).
- Behaviour when the granted folder itself is on a hostile FUSE/network filesystem (not a plugin
  author's capability).
- The real GPUI log renderer (F1's downstream): I showed the bytes leave the worker intact; whether
  GPUI interprets them is for the UI spike to confirm.

## How to run

```sh
# from repo root, with the dev shell env (or let run.sh nix-build the worker):
spikes/worker-breakout/run.sh
# or reuse pre-built binaries:
WORKER_BIN=$(nix build --no-link --print-out-paths .#worker)/bin spikes/worker-breakout/run.sh
```

`run.sh` is safe unattended: every worker run has a 6 s outer `timeout`, it only touches a private
`mktemp -d`, and it makes no outbound network connection (unlike the author's `worker-lab test`, whose
TCP control dials 1.1.1.1:443).
