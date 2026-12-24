#!/usr/bin/env bash
# Measures the wallpaper and prints plain tables. Hold the shared lock: flock LOCKFILE ./measure.sh
#   ./measure.sh [-b path to shader-wallpaper] [gpu] [export] [live] [start] [window] [others]     (all by default, about 4 minutes)
here=$(dirname "$(readlink -f "$0")")
bin=${CARGO_TARGET_DIR:-$here/target}/release/shader-wallpaper
[[ $1 == -b ]] && { bin=$2; shift 2; }
bin=$(readlink -f "$bin")
parts=${*:-gpu export live start window others}
[[ -x $bin ]] || { echo "build it first: cargo build --release"; exit 1; }
light=contour middle=koi heavy=earth
# Timings must not change while the driver swaps in better code behind our back. `gpu` shows what that does.
export AMD_DEBUG=nooptvariant

if [[ -z ${INSIDE:-} ]]; then
  tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
  unset WAYLAND_DISPLAY DISPLAY
  export MESA_SHADER_CACHE_DIR=$tmp/cache
  echo "$(date '+%F %H:%M'), load $(cut -d' ' -f1-3 /proc/loadavg), governor $(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor), battery $(cat /sys/class/power_supply/BAT0/status 2>/dev/null)"
  for part in $parts; do
    case $part in
    gpu)
      echo; echo "GPU TIME PER FRAME, 1920x1080, flat out, 120 frames each, milliseconds. 'compile' is without a cache"
      "$bin" bench --hour 12
      echo; echo "FIRST 12 FRAMES of three shaders, with AMD_DEBUG=nooptvariant and without"
      for s in mountains $middle $heavy; do echo "with     $("$bin" bench --hour 12 --frames 12 --each $s)"; echo "without  $(AMD_DEBUG= "$bin" bench --hour 12 --frames 12 --each $s)"; done
      echo; echo "THE SAME TABLE WITHOUT nooptvariant"
      AMD_DEBUG= "$bin" bench --hour 12
      echo; echo "HALF SIZE, 960x540"
      "$bin" bench --hour 12 --size 960x540 $light $middle $heavy ;;
    export)
      echo; echo "EXPORT AT 3840x2160, three times each"
      for s in $light $middle $heavy; do for i in 1 2 3; do "$bin" export $s --size 3840x2160 --at 12 --hour 12 -o "$tmp/$s.png" | sed "s|, at 12 s||;s| -> .*||"; done; done
      echo "one single GPU job: $("$bin" export $heavy --size 3840x2160 --at 12 --hour 12 --no-strips -o "$tmp/whole.png" | sed 's| -> .*||')"
      cmp <(tail -c +1 "$tmp/$heavy.png") "$tmp/whole.png" && echo "strips and one job give the same picture, byte for byte"
      echo "smaller file:       $("$bin" export $heavy --size 3840x2160 --at 12 --hour 12 --small -o "$tmp/small.png" | sed 's| -> .*||')" ;;
    *) INSIDE=1 "$here/../../tools/nested" -t 170 -c "$here/nested-120hz.toml" -- "$here/measure.sh" -b "$bin" "$part" ;;
    esac
  done
  echo; echo "load at the end $(cut -d' ' -f1-3 /proc/loadavg)"
  exit
fi

# Inside the test compositor. Its process is one of our parents.
compositor=$$
until [[ $(cat /proc/$compositor/comm) == .umbriel-wrappe || $(cat /proc/$compositor/comm) == umbriel || $compositor -le 1 ]]; do
  stat=$(cat /proc/$compositor/stat); compositor=$(cut -d' ' -f2 <<< "${stat##*) }"); done
umbriel msg cheatsheet-close; sleep 0.5
ctl() { "$bin" ctl "$@"; }
# The first frames differ, so numbers are only taken after eight of them.
begin() { "$bin" run --quiet --seconds 60 "$@" & pid=$!
  for _ in {1..200}; do [[ $(ctl status 2>/dev/null | jq '.screens[0].frames') -ge 8 ]] 2>/dev/null && return; sleep 0.05; done; echo "the wallpaper did not start: $*"; exit 1; }
end() { ctl quit > /dev/null; wait $pid; }
# measure SECONDS: sets the wallpaper's numbers (w*) and the compositor's (c*).
measure() { ctl reset > /dev/null
  { read -r _ _ _ wcpu _ wstat _ wgfx _ wrss _ wpss _ wvram _ wgtt _ mhz _ watt; read -r _ _ _ ccpu _ _ _ cgfx _; } < <("$bin" probe "$1" $pid $compositor)
  read -r fps timer p95 gaps < <(ctl status | jq -r '.screens[0]|"\(.fps) \(.gpu_ms) \(.gpu_ms_p95) \(.draw_gap_ms|"\(.p5) / \(.median) / \(.p95) / \(.max)")"'); }

case $parts in
live)
  echo; echo "RUNNING WALLPAPER on 1920x1080 at 120 Hz, scale 1.25, 5 s each. CPU and GPU in milliseconds per second (10 = 1%)"
  read -r _ _ _ ccpu _ _ _ cgfx _ _ _ _ _ _ _ _ _ mhz _ watt < <("$bin" probe 5 $compositor)
  printf '%-22s %6s | %7s %7s %7s %10s | %7s %7s | %5s %5s | %s\n' "shader, rate" fps CPU "(ticks)" GPU "GPU/frame" "Umb CPU" "Umb GPU" MHz watt "ms between frames: 5% / half / 95% / longest"
  row='%-22s %6s | %7s %7s %7s %10s | %7s %7s | %5s %5s | %s\n'
  printf "$row" "no wallpaper" - - - - - "$ccpu" "$cgfx" "$mhz" "$watt" -
  memory=()
  one() { begin "${@:2}"; measure 5; printf "$row" "$1" "$fps" "$wcpu" "$wstat" "$wgfx" "$timer" "$ccpu" "$cgfx" "$mhz" "$watt" "$gaps"; memory+=("$(printf '%-22s RSS %6s  PSS %6s  GPU memory %6s' "$1" "$wrss" "$wpss" "$(awk "BEGIN{print $wvram+$wgtt}")")"); end; }
  for s in $light $middle $heavy; do
    one "$s, its own" --shader $s; one "$s, 30" --shader $s --fps 30; one "$s, 60" --shader $s --fps 60; done
  one "$heavy, 30, half size" --shader $heavy --fps 30 --render-scale 0.5
  one "$heavy, 30, 0.75 size" --shader $heavy --fps 30 --render-scale 0.75
  begin --shader $heavy --fps 30; ctl pause > /dev/null; sleep 0.3; measure 5; printf "$row" "$heavy, paused" "$fps" "$wcpu" "$wstat" "$wgfx" - "$ccpu" "$cgfx" "$mhz" "$watt" -; end
  echo; echo "MEMORY in MB"; printf '%s\n' "${memory[@]}" ;;
start)
  echo; echo "START TO FIRST FRAME in milliseconds: from main() to the first eglSwapBuffers, and to the compositor showing it"
  t=$(date +%s%N); for _ in {1..20}; do "$bin" list > /dev/null; done; echo "starting the program itself: $((($(date +%s%N) - t) / 20000)) us on average"
  for s in $light $middle $heavy; do for cache in cold warm; do list=()
    for _ in {1..7}; do [[ $cache == cold ]] && rm -rf "$MESA_SHADER_CACHE_DIR"
      begin --shader $s; list+=("$(ctl status | jq -r '"\(.first_frame_ms) \(.first_present_ms)"')"); end; done
    printf '%-10s %s shader cache: first frame %s, shown %s  (median and highest of 7)\n' $s $cache "$(printf '%s\n' "${list[@]}" | cut -d' ' -f1 | sort -n | sed -n '4p;7p' | paste -sd/)" "$(printf '%s\n' "${list[@]}" | cut -d' ' -f2 | sort -n | sed -n '4p;7p' | paste -sd/)"; done; done ;;
window)
  echo; echo "WHAT THE COMPOSITOR PAYS under a 30 fps wallpaper ($light), 5 s each, milliseconds per second"
  row='%-52s %8s %8s\n'; printf "$row" "" "Umb CPU" "Umb GPU"
  only() { read -r _ _ _ ccpu _ _ _ cgfx _ < <("$bin" probe 5 $compositor); printf "$row" "$1" "$ccpu" "$cgfx"; }
  both() { measure 5; printf "$row" "$1" "$ccpu" "$cgfx"; }
  only "nothing at all"
  begin --shader $light --fps 30; both "wallpaper"
  "$bin" testwin --state window --pixels glass --seconds 100 & w=$!; umbriel settle; both "wallpaper, see-through window"; kill $w; wait $w 2>/dev/null
  "$bin" testwin --state window --pixels glass --blur --seconds 100 & w=$!; umbriel settle; both "wallpaper, see-through window with blur"
  ctl pause > /dev/null; both "the same, wallpaper paused"; ctl resume > /dev/null
  umbriel config set appearance.blur.optimized false > /dev/null; umbriel settle; both "blur, appearance.blur.optimized = false"; kill $w; wait $w 2>/dev/null; end ;;
others)
  echo; echo "HOW LONG A SMALL GPU JOB OF ANOTHER PROGRAM TAKES while $heavy runs at 30 fps, 5 s each"
  echo "no wallpaper                          $("$bin" latency 5)"
  for o in "--job-ms 0 --normal-priority" "--job-ms 0" "--job-ms 2" "--job-ms 1" "--job-ms 1 --normal-priority"; do
    begin --shader $heavy --fps 30 $o; ctl reset > /dev/null; l=$("$bin" latency 5)
    printf '%-37s %s   (wallpaper: %s ms of GPU per frame)\n' "$o" "$l" "$(ctl status | jq .screens[0].gpu_ms)"; end; done ;;
esac
