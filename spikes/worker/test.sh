#!/usr/bin/env bash
# Builds the worker spike and runs the hostile tests. Uses only files it makes in $TMPDIR. About 20 seconds.
# One test opens a TCP connection to 1.1.1.1 without sending data, to prove that the sandbox stops it.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${WORKER_BIN:-$(nix build --no-link --print-out-paths --max-jobs 1 --cores 4 "$here/../..#spike-worker")/bin}
exec "$out/worker-lab" test
