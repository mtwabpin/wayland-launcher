# The attacker-B vehicle, and why it is a fair model

`run.sh` (attacker A) drives the real, unmodified `worker`. For attacker B — native code running inside a
worker after an engine 0-day — I needed to run arbitrary machine code at the script's execution point.
Rather than reuse the author's `hostile` build or `src/attacks.rs` (which the coordinator correctly judged
not independent), this folder assembles its own vehicle. `run-native.sh` builds it:

```
<build>/src/host.rs      <- cp spikes/worker/src/host.rs      (BYTE-FOR-BYTE, never edited)
<build>/src/sandbox.rs   <- cp spikes/worker/src/sandbox.rs   (BYTE-FOR-BYTE, never edited)
<build>/src/proto.rs     <- cp spikes/worker/src/proto.rs     (BYTE-FOR-BYTE, never edited)
<build>/src/lib.rs       <- vehicle/lib.rs      (trimmed crate root: same now_ns/layer/MIB, no engine)
<build>/src/bin/probe-worker.rs <- vehicle/probe-worker.rs    (the native probe = attacker B)
<build>/src/bin/native-lab.rs   <- vehicle/native-lab.rs      (the harness/parent)
<build>/src/bin/dumpbpf.rs      <- vehicle/dumpbpf.rs         (worker-free BPF simulation of the filter)
<build>/Cargo.toml       <- vehicle/Cargo.toml   (libc/landlock/seccompiler only, same pinned versions)
```

## Why this is a faithful attacker-B model

- **The sandbox under test is identical.** host.rs, sandbox.rs and proto.rs are the committed files,
  copied verbatim at build time (not vendored, so they can never drift). The probe-worker is spawned by
  the committed `host::Worker::spawn`, so the clone flags, namespaces, capability drop, rlimits, MDWE,
  Landlock ruleset, closed descriptors and the seccomp filter are exactly what the real worker gets.
- **The probe runs at the right moment.** `probe-worker.rs` calls `sandbox::enter(ALL, …)` and only then
  runs the native probe — the same point where `worker.rs` would call `engine.run(script)`. Everything
  the probe does happens with every layer already closed.
- **What is removed is irrelevant to the attack surface.** The mlua/rquickjs engine is dropped. A native
  attacker (B) does not use the script engine; the engine changes none of the sandbox policy (which lives
  entirely in sandbox.rs) nor the host protocol (proto.rs/host.rs). Dropping it also keeps the build light
  (no vendored Lua/QuickJS C compile).
- **`layers` is exposed** (as the author's own `hostile` build does) only so the harness can run the
  *controls* with one layer off — e.g. the syscall sweep with seccomp off — proving the control attacks
  really work and that seccomp is the thing stopping them. The real worker always runs `layer::ALL`.

The probe never weakens the sandbox it is testing: in every "is it contained?" run, `layers == ALL`.
