#!/usr/bin/env bash
# Builds the worker spike and prints its measurements. Runs unattended in under a minute.
# usage: measure.sh [runs per variant, default 200]
# Hold the shared lock around it: flock $S/measure.lock ./measure.sh
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${WORKER_BIN:-$(nix build --no-link --print-out-paths --max-jobs 1 --cores 4 "$here/../..#spike-worker")/bin}
echo "kernel $(uname -r), $(nproc) threads, $(sed -n 's/^model name.*: //p' /proc/cpuinfo | head -1)"
exec "$out/worker-lab" bench "${1:-200}"
