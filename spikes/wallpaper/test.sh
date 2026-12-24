#!/usr/bin/env bash
# Checks the wallpaper in the headless test compositor. Prints one line per case: ok or FAIL, and the numbers.
# Each section runs in its own test compositor, all at the same time.
#   ./test.sh [path to shader-wallpaper] [section ...]
here=$(dirname "$(readlink -f "$0")")
bin=$(readlink -f "${1:-$(command -v shader-wallpaper || echo "${CARGO_TARGET_DIR:-$here/target}/release/shader-wallpaper")}")
if [[ -z ${INSIDE:-} ]]; then
  [[ -x $bin ]] || { echo "build it first: cargo build --release"; exit 1; }
  shift; sections=(${@:-pause hidden monitors shaders idle windowlist})
  tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT; bad=0
  for s in "${sections[@]}"; do
    INSIDE=1 "$here/../../tools/nested" -t 60 -c "$here/nested-120hz.toml" -- "$here/test.sh" "$bin" "$s" > "$tmp/$s" 2>&1 & pids+=($!); done
  for i in "${!sections[@]}"; do wait "${pids[$i]}" || bad=$((bad + 1)); cat "$tmp/${sections[$i]}"; done
  echo "== $(cat "$tmp"/* | grep -c '^ok ') ok, $(cat "$tmp"/* | grep -c '^FAIL ') failed, $bad of ${#sections[@]} sections with a problem"
  exit $((bad > 0))
fi
fails=0 out=HEADLESS-1
start() { "$bin" run --quiet --seconds 100 --shader rain --max-fps 30 "$@" & pid=$!
  for _ in {1..100}; do [[ $(ctl status 2>/dev/null | jq '.screens[0].frames') -gt 3 ]] 2>/dev/null && return; sleep 0.05; done; }
stop() { ctl quit > /dev/null; wait $pid; }
ctl() { "$bin" ctl "$@"; }
get() { ctl status | jq -r "$1"; }
frames() { get "[.screens[]|select(.output==\"${1:-$out}\").frames][0]"; }
clock() { get '.screens[0].time'; }
# check NAME CONDITION TEXT
check() { if [[ -n $2 ]] && awk "BEGIN{exit !($2)}"; then printf 'ok    %-46s %s\n' "$1" "$3"; else printf 'FAIL  %-46s %s   (%s)\n' "$1" "$3" "$2"; fails=$((fails + 1)); fi; }
# still NAME: no frames and next to no work for 2 seconds. moving NAME: frames at the cap.
sample() { sleep 0.4; ctl reset > /dev/null; read -r _ _ _ cpu _ _ _ gfx _ < <("$bin" probe 2 $pid); n=$(frames); }
still() { sample; check "$1" "$n == 0 && $cpu < 1 && $gfx < 0.5" "$n frames in 2 s, CPU $cpu ms/s, GPU $gfx ms/s"; }
moving() { sample; check "$1" "$n >= 55 && $n <= 63" "$n frames in 2 s, CPU $cpu ms/s, GPU $gfx ms/s"; }
window() { "$bin" testwin --seconds 60 "$@" & win=$!; umbriel settle; }
close_window() { kill $win; wait $win 2>/dev/null; umbriel settle; }

umbriel msg cheatsheet-close
case $2 in
pause)
echo "== scale and size"
start
check "buffer is the monitor's own pixels at 1.25" "$(get '.screens[0]|(.buffer=="1920x1080" and .logical=="1536x864" and .scale==1.25)|if . then 1 else 0 end')" "$(get '.screens[0]|"\(.logical) at \(.scale) -> \(.buffer)"')"
moving "draws at the cap"

echo "== told to pause"
ctl pause > /dev/null; still "paused"; a=$(clock); ctl resume > /dev/null; sleep 0.1; b=$(clock)
check "resumes without a jump" "$b - $a > 0 && $b - $a < 0.3" "animation time $a -> $b"
moving "moves again"
stop ;;

hidden)
echo "== hidden by a window"
start
for px in opaque promised full glass; do
  window --state fullscreen --pixels $px
  if [[ $px == glass || $px == full ]]; then sample; printf '      %-46s %s\n' "full screen, $px pixels" "$n frames in 2 s"; else still "full screen, $px pixels"; fi
  close_window
done
window --state maximized; sample; printf '      %-46s %s\n' "maximized, gaps around it" "$n frames in 2 s"
umbriel msg window-toggle-maximize-to-edges; umbriel settle; still "maximized to the edges"
a=$(clock); umbriel msg workspace-next; umbriel settle; b=$(clock); moving "window on another workspace"
check "no jump after being hidden" "$b - $a < 1" "animation time $a -> $b"
umbriel msg workspace-previous; umbriel settle; close_window; moving "window closed"
stop ;;

monitors)
echo "== monitor off, removed, added"
start
umbriel msg dpms-off; still "power off"; umbriel msg dpms-on; moving "power on again"
umbriel output-create VIRT-1 1280x720@60; sleep 1; ctl reset > /dev/null; sleep 2
check "added monitor gets a wallpaper" "$(frames VIRT-1) > 50" "$(get '.screens|map("\(.output) \(.buffer)")|join(", ")')"
umbriel output-destroy VIRT-1; sleep 0.5
check "removed monitor is forgotten" "$(get '.screens|length') == 1" "$(get '.screens|map(.output)|join(", ")')"
umbriel msg output-disable $out; sleep 0.5; check "no monitor at all" "$(get '.screens|length') == 0" "$(get '.screens|length') monitors"
umbriel msg output-enable $out; sleep 0.5; moving "monitor back"
stop ;;

shaders)
echo "== shaders"
start
bad=$(mktemp --suffix=.frag); printf '// @name Broken\n// @fps 30\nvoid main1() {}\nvoid mainImage(out vec4 color, in vec2 p) {\n  color = vec4(p / resolution, nothere, 1.0);\n}\n' > "$bad"
message=$(ctl shader "$bad" 2>&1); check "error names the line" "$(grep -c "$(basename "$bad"):5:" <<< "$message") >= 1" "$(tr '\n' ' ' <<< "$message" | cut -c1-150)"
check "keeps the old wallpaper" "$(get '.screens[0].shader=="rain"|if . then 1 else 0 end')" "$(get '.screens[0].shader')"; moving "and keeps moving"
for s in color:#123456 dunes; do ctl shader "$s" > /dev/null; sleep 0.3; check "$s draws once" "$(frames) >= 1" "$(get '.screens[0]|"\(.shader), animated \(.animated)"')"; still "$s then stops"; done
umbriel output-create VIRT-2 1280x720@60 > /dev/null; sleep 0.7
check "a monitor added later gets the new one" "$(get '[.screens[]|select(.output=="VIRT-2" and .shader=="dunes")]|length') == 1" "$(get '.screens|map("\(.output) \(.shader)")|join(", ")')"
ctl shader mountains VIRT-2 > /dev/null; check "one shader for one monitor" "$(get '[.screens[]|select(.output=="VIRT-2" and .shader=="mountains")]|length') == 1" "$(get '.screens|map("\(.output) \(.shader)")|join(", ")')"
umbriel output-destroy VIRT-2; rm -f "$bad"
ctl shader contour > /dev/null; ctl max-fps 60 > /dev/null; sample; check "@fps 10 wins over --max-fps 60" "$n >= 19 && $n <= 21" "$n frames in 2 s"
stop ;;

idle)
echo "== idle"
start --idle 2; sleep 2.5; still "idle"; check "says so" "$(get 'if .idle then 1 else 0 end')" "idle $(get .idle)"
a=$(clock); wtype -k Shift_L; sleep 0.1; check "a key press wakes it" "$(get 'if .idle then 0 else 1 end')" "idle $(get .idle), animation time $a -> $(clock)"
sleep 0.5; stop ;;

windowlist)
echo "== window list (--pause-behind maximized)"
start --pause-behind maximized
window --state fullscreen --pixels glass; still "see-through full-screen window"; close_window
window --state fullscreen
umbriel msg workspace-next; umbriel settle; sample; printf '      %-46s %s\n' "full screen on ANOTHER workspace (should move)" "$n frames in 2 s"
umbriel msg workspace-previous; umbriel settle; close_window
window --state maximized; sample; printf '      %-46s %s\n' "maximized, gaps around it (should stop)" "$n frames in 2 s"
close_window; moving "window closed"
stop ;;
*) echo "FAIL  no such section: $2"; exit 1 ;;
esac
exit $((fails > 0))
