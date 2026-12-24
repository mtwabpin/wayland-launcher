#!/usr/bin/env bash
# Every number for the UI prototype, on both backends. Runs unattended, in a headless compositor.
#   flock $S/measure.lock ./measure.sh [startup] [reopen] [idle] [scroll] [card] [minute]     (default: all, about 8 minutes)
# UI_BIN=target/release uses binaries built by hand instead of the Nix package.
set -euo pipefail
self=$(readlink -f "${BASH_SOURCE[0]}")
source "$(dirname "$self")/test/lib.sh"
backends=(standard fast)

# ---------- these run inside the compositor ----------

in_launch() { settle; "$kit" launch "$1" "$UI_BIN/ui-$2" --bench startup --quiet; }
in_warm() { # the first start fills the shader cache of this fresh home folder and isn't counted
  settle; "$kit" launch 1 "$UI_BIN/ui-$1" --bench startup --quiet >/dev/null
  "$kit" launch 25 "$UI_BIN/ui-$1" --bench startup --quiet
}
in_steps() { settle; for _ in 1 2 3; do "$UI_BIN/ui-$1" --bench startup; done | grep '^step' | tail -11; }
in_reopen() { settle; "$UI_BIN/ui-$1" --bench reopen --runs 30 --seconds 30 --quiet; }
in_idle() { # backend, label, flags
  settle; wtype -s 60000 & # a keyboard, so the prompt has focus and its caret blinks
  sleep 0.2
  local b=$1 label=$2; shift 2
  "$UI_BIN/ui-$b" --seconds 25 --quiet "$@" >/dev/null & local app=$!
  sleep 2.5; "$kit" sample $app 18 "$b $label"
}
row() { # turns the output of a bench into one line
  awk -v label="$1" '
    { for (i = 2; i <= NF; i++) { split($i, kv, "="); v[$1, kv[1]] = kv[2] }
      for (i = 1; i < NF; i++) if ($i ~ /^(cpu|gpu)_/) w[$i] = $(i + 1)
      if ($1 == "own_mib") own = $2 ">" $4 }
    END { s = "interval_ms"; d = "log_draw_ms"
      printf "%-30s %5d %6.2f %6.2f %6.2f %6.1f %4d   %5.2f %5.2f   %5.1f %6.2f   %5.1f %6.2f   %s\n", label, v[s,"n"], v[s,"median"], v[s,"p95"],
        v[s,"p99"], v[s,"worst"], v[s,"missed"], v[d,"median"], v[d,"p95"], w["cpu_percent"], w["cpu_ms_per_frame"], w["gpu_percent"], w["gpu_ms_per_frame"], own }'
}
in_scroll() { # hz
  settle; "$kit" pointer 1920 1080 wait:120000 &
  local b app
  for b in "${backends[@]}"; do
    "$UI_BIN/ui-$b" --bench scroll --log 10 --seconds 6 --quiet | row "$b empty log (baseline)"
    "$UI_BIN/ui-$b" --bench scroll --seconds 10 --quiet | row "$b steady scroll"
    "$UI_BIN/ui-$b" --bench wheel --seconds 10 --quiet > "$out/wheel" & app=$!
    sleep 1.5; "$kit" pointer 1920 1080 "wheel:900,600,7.5,$1,25"; wait $app
    row "$b wheel events" < "$out/wheel"
  done
}
in_card() { # backend, path
  settle
  local size fps
  for size in 400x250 800x500; do for fps in 30 60; do
    "$UI_BIN/ui-$1" --bench card --card $size --fps $fps --card-path "$2" --seconds 7 --quiet > "$out/card-$1-$2"
    row "$1 $2 $size $fps fps" < "$out/card-$1-$2"
    awk '/^card_/ { sub("card_", "", $1); split($3, m, "="); split($4, p, "="); printf "    %s %s/%s", $1, m[2], p[2] } END { print "   (ms, median/p95)" }' "$out/card-$1-$2"
  done; done
}
in_scroll_minute() { settle; "$UI_BIN/ui-$1" --bench scroll --seconds 65 --warmup 3 --quiet | row "$1 scrolling one minute"; }
in_minute() { settle; "$UI_BIN/ui-$1" --bench card --card 800x500 --fps 60 --card-path "$2" --seconds 65 --warmup 3 --quiet | row "$1 $2 one minute"; }

if [[ ${1:-} == inside ]]; then shift; "in_$1" "${@:2}"; exit; fi

# ---------- these start the compositors ----------

head_row() { printf '%-30s %5s %6s %6s %6s %6s %4s   %5s %5s   %5s %6s   %5s %6s   %s\n' "$1" n median p95 p99 worst miss draw p95 cpu% ms/fr gpu% ms/fr own_mib; }

startup() {
  echo "== Launch to first frame, ms, 120 Hz. Times are counted from fork, by the clock of the program that starts it"
  for b in "${backends[@]}"; do
    echo "-- $b, 25 warm runs"; nested nested 60 warm "$b"
    echo "-- $b, 6 cold runs, each with an empty home folder and the program dropped from the page cache"
    for _ in 1 2 3 4 5 6; do
      python3 -c 'import os,sys; f=os.open(sys.argv[1],os.O_RDONLY); os.posix_fadvise(f,0,0,os.POSIX_FADV_DONTNEED)' "$UI_BIN/ui-$b"
      nested nested 20 launch 1 "$b" | awk '/app_says/ { sub("median=", "", $3); printf "%s ", $3 }'
    done; echo
    echo "-- $b, where a warm start goes"; nested nested 20 steps "$b"
  done
}
reopen() {
  echo "== Open a new window in a running process, ms, 30 times"
  for b in "${backends[@]}"; do echo "-- $b"; nested nested 45 reopen "$b" | awk '/^reopen /{ last = $0 } /^reopen_ms/ { print; print "   last run: " last } /^reopen_own/'; done
}
idle_pair() { for b in "${backends[@]}"; do nested nested 40 idle "$b" "$@" & done; wait; }
idle() { # one copy of a program at a time: copies share memory
  echo "== At rest, 18 s each, 10000 log lines. pss and own count swapped memory too, own is what no other program could share"
  idle_pair "open, caret blinks"
  idle_pair "open, steady caret" --steady
  idle_pair "open, empty log" --steady --log 1
  idle_pair "closed but resident" --hidden
}
scroll() {
  for hz in 120:nested 60:60hz; do
    echo "== Scrolling 10000 lines at ${hz%:*} Hz. Interval between frames, then CPU time to draw the log, then the whole process"
    head_row "ms"; nested "${hz#*:}" 90 scroll "${hz%:*}"
  done
  echo "   GPUI Fast redraws once about 100 ms after the last wheel event. The wheel rows count that pause as missed frames, 12 at 120 Hz"
  echo "   and 5 at 60 Hz, but nothing was moving any more."
}
card() {
  echo "== Live GLSL card on a 120 Hz screen. Interval between pictures, cpu and gpu are the whole process"
  head_row "ms"
  for way in "standard image" "fast image" "fast dynamic" "fast dmabuf"; do nested nested 60 card $way; done
}
minute() {
  echo "== Does memory grow? One minute of an 800x500 card at 60 fps, and one of scrolling, all at the same time"
  head_row "ms"
  for way in "standard image" "fast dynamic" "fast dmabuf"; do nested nested 80 minute $way & done
  for b in "${backends[@]}"; do nested nested 80 scroll_minute $b & done; wait
}

export out; out=$(mktemp -d "$TMPDIR/ui-measure.XXXXXX")
echo "$(date '+%F %T'), $(nproc) threads, load average $(cut -d' ' -f1-3 /proc/loadavg), $UI_BIN"
for b in "${backends[@]}"; do echo "ui-$b: $(stat -Lc %s "$UI_BIN/ui-$b" | numfmt --to=iec) binary"; done
for part in ${*:-startup reopen idle scroll card minute}; do "$part"; echo "   load average now $(cut -d' ' -f1-3 /proc/loadavg)"; done
