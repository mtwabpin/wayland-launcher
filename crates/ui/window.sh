#!/usr/bin/env bash
# Do the settings under [window] do what they say? The real program with a home of its own for each part, driven with real keys in a throwaway compositor.
# Edges and heights are measured in pictures of it. Says ok or FAIL for each point.
#   crates/ui/window.sh [folder for pictures]      after `tools/build`
# ONLY="width place": only these parts. Each has a compositor of its own and needs nothing from the others.
# UI_BIN: a folder with other programs to test, also a package.
set -euo pipefail
self=$(readlink -f "${BASH_SOURCE[0]}") root=$(cd "$(dirname "$self")/../.." && pwd)
: "${TMPDIR:=/tmp}"; export bin=${UI_BIN:-$root/drops/build}; [[ -d $bin/bin ]] && bin=$bin/bin
limit=70 # Seconds for one part.
parts=(width)
# The screens of a part: size and scale. All others have the first one.
declare -A screens=([all]="1920x1080 1")

# ---------- the parts ----------

width() {
  begin; is "840 as before" 840 "$(wide)"; is "in the middle" 540 "$(left)"; local top; top=$(top); is "with the top where it was" 230 "$top"
  local w
  for w in 480 600 1600 1000; do
    choose width $w; is "$w, at once" $w "$(wide $w)"; is "  in the middle" $(((1920 - w) / 2)) "$(left $w)"; is "  and as high up" "$top" "$(top $w)"
  done
  wtype e; sleep 0.4; is "the results have the width" 1000 "$(wide results)"; choose width 480; is "and follow it" 480 "$(wide results-480)"; wtype -k Escape
  # The page with its slider: the keys change it, and the window follows while the page is open.
  line "settings window.width" 1; is "a page too" 480 "$(wide page)"
  choose width 600; wtype -k Tab; sleep 0.2; shot slider; wtype -k Right; sleep 0.6; is "one step of the slider on the page" 620 "$(wide slider-1)"
  wtype -k Right -k Right; sleep 0.6; is "two more" 660 "$(wide slider-3)"
  hide; show; is "hidden and shown again" 660 "$(wide again)"
  end
}

# ---------- what they need ----------

# Starts the launcher with these lines in [window], and shows it. Nothing else is in its log.
begin() { settings "$@"; "$bin/launcher-ui" --seconds $((limit - 5)) >> "$shots/log-$part" 2>&1 & pid=$!; until_yes 10 "$bin/launcher" status; show; }
end() { "$bin/launcher" quit; wait $pid || true; }
show() { "$bin/launcher" show "$@"; await 5 mapped; sleep 0.5; }
hide() { "$bin/launcher" hide; await 3 not mapped; }
# config.toml with these lines in [window]. A panel that lets nothing through can be measured. `more` holds lines for the start of the file.
settings() { mkdir -p "$XDG_CONFIG_HOME/launcher"; printf '%s\n' "glass = 0" "${more:-}" "[window]" "$@" > "$XDG_CONFIG_HOME/launcher/config.toml"; }
# One setting while it runs, as the user does it: choose width 1000
choose() { "$bin/launcher" run --wait "config window.$1 $2" > /dev/null; sleep "${3:-0.5}"; }
line() { wtype -- "$1"; sleep 0.3; wtype -k Return; sleep "${2:-0.6}"; }

# A picture, and where the panel is in it: "<left> <top> <width> <height>" in the pixels of a screen with the scale 1. The wallpaper is white, the shadow makes it
# half as bright at most, and the panel is dark.
shot() { grim "$shots/$part-$1.png"; }
box() {
  shot "${1:-now}"
  magick "$shots/$part-${1:-now}.png" -colorspace gray -threshold 35% -format '%@' info: | tr 'x+' '  ' |
    awk -v s="$scale" '{ r = 1 / s; printf "%.0f %.0f %.0f %.0f\n", $3 * r, $4 * r, $1 * r, $2 * r }'
}
left() { box "$@" | cut -d' ' -f1; }
top() { box "$@" | cut -d' ' -f2; }
wide() { box "$@" | cut -d' ' -f3; }
high() { box "$@" | cut -d' ' -f4; }

mapped() { umbriel layers 2>/dev/null | cut -f2,4 | grep -qx $'launcher\tyes'; }
not() { ! "$@"; }
until_yes() { local i; for ((i = 0; i < $1 * 20; i++)); do "${@:2}" > /dev/null 2>&1 && return; sleep 0.05; done; return 1; }
await() { until_yes "$@" || echo "  FAIL  waited $1 s in vain for: ${*:2}"; } # When it is no point of its own.
say() { local text=$1; shift; if "$@" >/dev/null 2>&1; then echo "  ok    $text"; else echo "  FAIL  $text"; fi; }
# is <what> <number wanted> <number measured> [how far away it may be, else 1]
is() { say "$1: $3" near "$2" "$3" "${4:-1}"; }
near() { (($1 - $2 <= $3 && $2 - $1 <= $3)); }

inside() {
  # It types and clicks, so never on a real screen.
  [[ ${XDG_RUNTIME_DIR:-} == */nested.*/run ]] || { echo "only inside tools/nested" >&2; exit 2; }
  umbriel msg cheatsheet-close >/dev/null 2>&1 || true
  # The seat needs a keyboard that stays: without one the window loses the focus after every wtype, and hides.
  wtype -s $((limit * 1000)) & sleep 0.2
  swaybg -c '#ffffff' >/dev/null 2>&1 & sleep 0.3
  # No app and no plugin of this computer.
  mkdir -p "$XDG_DATA_HOME/applications"; export XDG_DATA_DIRS="$shots/none"; rm -f "${shots:?}"/{started,typed}
  printf '[Desktop Entry]\nType=Application\nName=Zebra test\nExec=touch %s/started\n' "$shots" > "$XDG_DATA_HOME/applications/zebra.desktop"
  "$part"; echo "the end"
}
export part scale shots
if [[ ${1:-} == inside ]]; then inside; exit; fi

shots=$(realpath -m "${1:-$TMPDIR/ui-window}"); mkdir -p "$shots"; read -ra some <<< "${ONLY:-${parts[*]}}"; failed=0
for part in "${some[@]}"; do [[ " ${parts[*]} " == *" $part "* ]] || { echo "no part “$part”, only: ${parts[*]}"; exit 2; }; done
for part in "${some[@]}"; do
  start=$SECONDS; read -r mode scale <<< "${screens[$part]:-${screens[all]}}"
  printf '[general]\nxwayland = false\nautostart = []\n[output.HEADLESS-1]\nmode = "%s@120"\nscale = %s\n' "$mode" "$scale" > "$shots/nested-$part.toml"
  "$root/tools/nested" -t $limit -c "$shots/nested-$part.toml" -- bash "$self" inside > "$shots/said-$part" 2>&1 || true
  echo "$part, $mode with scale $scale, $((SECONDS - start)) s"
  grep -v '^the end$' "$shots/said-$part" || true
  grep -q '^the end$' "$shots/said-$part" || { echo "  FAIL  it stopped before the end"; failed=1; }
  ! grep -q '^  FAIL' "$shots/said-$part" || failed=1
done
echo "pictures: $shots"
exit $failed
