#!/usr/bin/env bash
# The pictures of the site, from the launcher in test compositors with made-up data, dark and light. Takes less than a minute.
#   nix develop -c site/scripts/pictures.sh <folder with the programs of the launcher>
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd) bin=$(readlink -f "${1:?the folder with the programs}")
new=$here/../.recorded/pictures; mkdir -p "$new" "$here/../src/pictures"
for theme in dark light; do   # five at once: each needs a graphics driver and about 250 MB
  jobs=(); for part in log ask wallpaper settings agenda; do
    "$here/../../tools/nested" -t 40 -- bash "$here/pictures-inside.sh" "$bin" "$new" "$theme" "$part" & jobs+=($!)
  done; for job in "${jobs[@]}"; do wait "$job"; done
done
cd "$new"
# -strip: nothing in the files but the picture.
for p in *.png; do magick "$p" -strip -resize "$([[ $p == koi-* ]] && echo 1920x || echo 1600x)" -quality "$([[ $p == koi-* ]] && echo 60 || echo 82)" "$here/../src/pictures/${p%.png}.webp" & done; wait
ls -la "$here/../src/pictures"
