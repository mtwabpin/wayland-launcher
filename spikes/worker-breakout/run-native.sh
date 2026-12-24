#!/usr/bin/env bash
# Independent attacker-B probe (native code inside the worker), plus the attacker-A gaps run.sh missed.
# It does NOT reuse spikes/worker's hostile build or src/attacks.rs. It assembles its own vehicle:
# host.rs, sandbox.rs and proto.rs are copied BYTE-FOR-BYTE from spikes/worker at build time (so the
# sandbox under test is provably identical), and the mlua/rquickjs engine is replaced by a native probe
# that runs at the exact point the script would (see vehicle/PATCH.md).
#
# Safe unattended: native-lab wraps itself (<=4 workers at once, per-worker time + memory + CPU limits,
# PDEATHSIG), and this script puts a hard `timeout` around the whole run. Reuses WORKER_BIN if set.
#   ./run-native.sh            # builds vehicle + (if needed) nix-builds the real worker, then runs
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
src="$root/spikes/worker/src"               # the committed worker (never modified)
jobs="${CARGO_BUILD_JOBS:-4}"
build="${NB_BUILD:-${TMPDIR:-/tmp}/worker-breakout-native}"  # OUTSIDE the repo; persisted so rebuilds cache
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$build/target}"

# --- the real worker, for the attacker-A section --------------------------------------------------
if [ -z "${WORKER_BIN:-}" ]; then
  echo "building $root#spike-worker (cached after first time) ..." >&2
  if out=$(nix build --no-link --print-out-paths --max-jobs 1 --cores "$jobs" "$root#spike-worker" 2>/dev/null); then
    WORKER_BIN="$out/bin"
  else
    echo "WARN: could not nix-build the worker; attacker-A section will be skipped." >&2
  fi
fi
export WORKER_BIN="${WORKER_BIN:-}"

# --- assemble the vehicle crate (verbatim sandbox + our additions) --------------------------------
for f in host.rs sandbox.rs proto.rs; do
  [ -f "$src/$f" ] || { echo "FATAL: $src/$f not found" >&2; exit 2; }
done
mkdir -p "$build/src/bin"
cp "$src/host.rs" "$src/sandbox.rs" "$src/proto.rs" "$build/src/"
cp "$here/vehicle/lib.rs"          "$build/src/lib.rs"
cp "$here/vehicle/probe-worker.rs" "$build/src/bin/probe-worker.rs"
cp "$here/vehicle/native-lab.rs"   "$build/src/bin/native-lab.rs"
cp "$here/vehicle/dumpbpf.rs"      "$build/src/bin/dumpbpf.rs"
cp "$here/vehicle/Cargo.toml"      "$build/Cargo.toml"
[ -f "$here/vehicle/Cargo.lock" ] && cp "$here/vehicle/Cargo.lock" "$build/Cargo.lock"

echo "building vehicle (cargo, -j$jobs) ..." >&2
( cd "$build" && cargo build --release -j "$jobs" ) || { echo "FATAL: vehicle build failed" >&2; exit 2; }
# keep the pinned lock in the committed folder
cp "$build/Cargo.lock" "$here/vehicle/Cargo.lock" 2>/dev/null || true

# --- run (hard outer timeout; native-lab enforces its own per-worker caps) ------------------------
echo
echo "== 1. Authoritative filter check (no worker): simulate the seccomp BPF over every syscall nr =="
timeout 30 "$build/target/release/dumpbpf"
timeout 180 "$build/target/release/native-lab" "${1:-all}"
rc=$?
echo
if [ "$rc" -eq 0 ]; then echo "run-native.sh: nothing got through (exit 0)"; else echo "run-native.sh: something got through or the run was cut (exit $rc)"; fi
exit "$rc"
