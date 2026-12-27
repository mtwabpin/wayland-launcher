#!/usr/bin/env bash
# What the pages say about commands, settings and plugins, and what the demo answers, comes from the launcher itself. This asks it, in test
# compositors without anything of yours, and writes src/data/. Takes about half a minute.
#   nix develop -c site/scripts/record.sh <folder with the programs of the launcher, such as result/bin>
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd) bin=$(readlink -f "${1:?the folder with the programs}")
out=$here/../.recorded; rm -rf "$out"; mkdir -p "$out"; jobs=()
for part in commands settings plugins answers steps; do
  "$here/../../tools/nested" -t 55 -- bash "$here/record-inside.sh" "$bin" "$out" "$part" "$here/$part.txt" & jobs+=($!)
done
for job in "${jobs[@]}"; do wait "$job"; done
node "$here/data.mjs"
