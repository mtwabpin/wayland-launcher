#!/usr/bin/env bash
# Final numbers for milestone 0: every measure script, one part after the other, nothing side by side.
#   spikes/measure-all.sh OUTPUT_FOLDER [part ...]       about 18 minutes for all; run it on a quiet machine, inside `nix develop`
# Before each part it notes the load average (which still holds the part before) and, over 3 idle seconds, how busy the
# processor and the graphics chip are with other people's work. Builds nothing: give it the packages in WORKER, WALLPAPER and UI.
set -uo pipefail
here=$(dirname "$(readlink -f "$0")"); out=$(realpath -m "${1:?output folder}"); shift; mkdir -p "$out"
: "${WORKER:?}" "${WALLPAPER:?}" "${UI:?}"; export WORKER_BIN=$WORKER/bin UI_BIN=$UI/bin
unset LD_LIBRARY_PATH # the packages must find their own libraries
cpu() { awk '/^cpu /{ print $2+$3+$4+$6+$7+$8+$9, $5 }' /proc/stat; }
around() {
  local a b i=0 g=0; read -ra a < <(cpu)
  for _ in {1..30}; do sleep 0.1; g=$((g + $(cat /sys/class/drm/card1/device/gpu_busy_percent))); done; read -ra b < <(cpu)
  awk -v b=$((b[0] - a[0])) -v i=$((b[1] - a[1])) -v g=$g -v l="$(cut -d' ' -f1-3 /proc/loadavg)" 'BEGIN { printf "others use %.1f of 12 threads, GPU %.0f%% busy, load average %s", 12 * b / (b + i), g / 30, l }'
}
memory() { # does the memory of a scrolling log level off? Both backends for 4 minutes
  echo "MEMORY WHILE SCROLLING, own memory (private pages) in MiB every 20 s, 10000 lines at 120 Hz"
  "$here/../tools/nested" -t 290 -c "$here/ui/test/nested.toml" -- bash -c '
    umbriel msg cheatsheet-close > /dev/null 2>&1
    for b in standard fast; do "$UI_BIN/ui-$b" --bench scroll --seconds 255 --quiet > /dev/null 2>&1 & pids+=($!); done
    sleep 5
    for t in {0..12}; do for i in 0 1; do m[i]+=" $(awk "/^Private/{ s += \$2 } END { printf \"%.1f\", s / 1024 }" /proc/${pids[i]}/smaps_rollup)"; done; sleep 20; done
    echo "standard ${m[0]}"; echo "fast     ${m[1]}"; wait'
}
for part in ${*:-worker wallpaper-gpu wallpaper-export wallpaper-live wallpaper-start wallpaper-window wallpaper-others ui-startup ui-reopen ui-idle ui-scroll ui-card ui-minute memory}; do
  sleep 4; before=$(around); start=$SECONDS
  { echo "### $part, $(date '+%F %H:%M:%S')"; echo "### before: $before"
    case $part in
      worker) "$here/worker/measure.sh" ;;
      wallpaper-*) "$here/wallpaper/measure.sh" -b "$WALLPAPER/bin/shader-wallpaper" "${part#*-}" ;;
      ui-*) "$here/ui/measure.sh" "${part#*-}" ;;
      memory) memory ;;
    esac
    echo "### exit $?"; sleep 4; echo "### after: $(around)"
  } > "$out/$part.txt" 2>&1
  echo "$part $((SECONDS - start)) s | $before"
done
