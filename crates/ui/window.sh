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
parts=(width place moving scale1 scale125 scale15 scale2 small)
# The screens of a part: size and scale. All others have the first one.
declare -A screens=([all]="1920x1080 1" [scale125]="1920x1080 1.25" [scale15]="2560x1440 1.5" [scale2]="2560x1440 2" [small]="1024x600 1")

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

# Drop 10 has the top edge there: the window is as high as it can get, and the compositor centers it.
place() {
  begin 'place = "top"'; is "at the top, below a bar" 52 "$(top top)"; is "in the middle from left to right" 540 "$(left top)"
  choose place middle; say "the window is there" mapped; is "and in the middle at once" 230 "$(top middle)"
  wtype zeb; sleep 0.4; shot text; choose place top 0.8; is "with a text in the prompt" 52 "$(top text-top)"
  choose place middle 0.8; say "it is the same as before, with the results" same text text-back
  wtype r; sleep 0.4; wtype -k Return; say "and Enter starts what was typed" until_yes 3 test -e "$shots/started"; await 3 not mapped
  show; is "hidden and shown again" 230 "$(top again)"
  # With a page: what has the focus, what was typed there, and where it is.
  line "settings" 1; wtype glas; sleep 0.8; wtype -k Tab; sleep 0.4; shot page; choose place top 0.8; is "with a page" 52 "$(top page-top)"
  choose place middle 0.8; say "it is the same as before, with the focus" same page page-back
  wtype -k Right; sleep 0.6; say "which has the keyboard" not same page page-back
  wtype -k Escape; sleep 0.3; choose place top 0; choose place middle 0; choose place top 0.8; is "three times at once" 52 "$(top thrice)"
  say "one window" test "$(umbriel layers | cut -f2,4 | grep -cx $'launcher\tyes')" = 1; wtype "\$ touch $shots/typed" -k Return; say "with the keyboard" until_yes 3 test -e "$shots/typed"
  "$bin/launcher" run "config window.place middle" > /dev/null; "$bin/launcher" hide; sleep 0.6; say "hidden while it moves, it stays hidden" not mapped
  show; is "until it is shown" 230 "$(top hidden)"
  wtype zeb; sleep 0.3; "$bin/launcher" run "config window.place top" > /dev/null; "$bin/launcher" hide; show; shot fresh
  rm -f "${shots:?}/typed"; wtype "\$ touch $shots/typed" -k Return; say "and has no text from before then" until_yes 3 test -e "$shots/typed"
  end
}

# What is typed while the window moves reaches it, in the right order, and nothing goes to the program below.
moving() {
  foot -c /dev/null sh -c "cat > $shots/below" 2>/dev/null & until_yes 10 eval 'umbriel windows | grep -q foot'; sleep 0.3
  begin; : > "$shots/arrived"
  local i to all=abcdefghijklmnopqrstuvwxyz whole=0 rounds=12
  for ((i = 1; i <= rounds; i++)); do
    to=top; ((i % 2)) || to=middle
    (sleep 0.0$((i % 7)); exec "$bin/launcher" run "config window.place $to" > /dev/null) & wtype -d 8 "\$ echo $i-$all >> $shots/arrived" -k Return; wait $!
    if until_yes 3 grep -qx -- "$i-$all" "$shots/arrived"; then whole=$((whole + 1)); else echo "  round $i: $(tail -1 "$shots/arrived")"; shot "round-$i"; wtype -M ctrl a -m ctrl -k BackSpace; fi
  done
  say "typed into the prompt while the window moves: $whole of $rounds lines arrive whole" test $whole = $rounds
  # The field on the page `settings`, which shows what was typed so far.
  line "settings" 1; choose place middle; whole=0
  for i in 1 2 3 4 5 6; do
    wtype -M ctrl a -m ctrl -k BackSpace; sleep 0.5; wtype "never found $i"; sleep 0.8; shot field
    wtype -M ctrl a -m ctrl -k BackSpace; sleep 0.5
    ("$bin/launcher" run "config window.place top" > /dev/null) & wtype -d 15 "never found $i"; wait $!; choose place middle 0.8
    if same field "field-$i"; then whole=$((whole + 1)); fi
  done
  say "typed into a field of a page: $whole of 6 texts are whole" test $whole = 6
  end; sleep 0.2; wtype end -k Return; sleep 0.3
  say "nothing went to the program below: $(tr -d '\0' < "$shots/below")" test "$(tr -d '\0\n' < "$shots/below")" = end
}

# Every width with every size of the letters, on a screen of this scale. What the last line has no room for has left, so its end is empty.
sizes() {
  begin; line help 1 # A chosen entry with rows in it has the longest last line of all.
  local w z most high top
  for z in 0.8 1.0 1.5; do
    "$bin/launcher" run --wait "config font.size $z" > /dev/null
    for w in 480 840 1600; do
      choose width $w 0.6
      read -r most high top <<< "$(awk -v w=$w -v z=$z -v W=$screen_wide -v H=$screen_high 'BEGIN { m = w * z; if (m > W - 40) m = W - 40; h = 620 * z; if (h > H - 40) h = H - 40; print int(m), int(h), int((H - h) / 2) }')"
      is "letters $z, width $w" $most "$(wide $z-$w)" 2; is "  its top" $top "$(top $z-$w)" 2; say "  the last line ends in time" ends $z-$w $z
      wtype e; sleep 0.4; say "  with results too" ends $z-$w-results $z; wtype -k Escape; sleep 0.2
      wtype -k Down; sleep 0.3; say "  with an entry of the log too" ends $z-$w-entry $z; wtype -k Escape; sleep 0.2
    done
  done
  end
}
scale1() { sizes; }
scale125() { sizes; }
scale15() { sizes; }
scale2() { sizes; }
small() {
  sizes; begin 'width = 1600' 'place = "top"'
  is "1600 at the top" 984 "$(wide top)"; is "below the bar" 52 "$(top top)"; line help 1; say "and the bottom is on the screen: $(($(top log) + $(high log)))" test $(($(top log) + $(high log))) -le 580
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

# ends <picture> <letters>: at the right end of the last line is only the background. Letters that are cut off would reach it.
ends() {
  local l t w h z=$2; read -r l t w h <<< "$(box "$1")"
  local crop; crop=$(awk -v l="$l" -v t="$t" -v w="$w" -v h="$h" -v z="$z" -v s="$scale" 'BEGIN { printf "%dx%d+%d+%d", 13 * z * s, 16 * z * s, (l + w - 3 - 13 * z) * s, (t + h - 27 * z) * s }')
  [[ $(magick "$shots/$part-$1.png" -crop "$crop" +repage -format '%k' info:) == 1 ]]
}
# Does it look as in that picture, but for a caret that blinks? Takes the second one now. Without a number from `compare` it is a no.
same() { shot "$2"; (($(magick compare -metric AE "$shots/$part-$1.png" "$shots/$part-$2.png" null: 2>&1 | grep -o '^[0-9]*' || echo 99999) < 60)); }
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
export part scale shots screen_wide screen_high
if [[ ${1:-} == inside ]]; then inside; exit; fi

shots=$(realpath -m "${1:-$TMPDIR/ui-window}"); mkdir -p "$shots"; read -ra some <<< "${ONLY:-${parts[*]}}"; failed=0
for part in "${some[@]}"; do [[ " ${parts[*]} " == *" $part "* ]] || { echo "no part “$part”, only: ${parts[*]}"; exit 2; }; done
for part in "${some[@]}"; do
  start=$SECONDS; read -r mode scale <<< "${screens[$part]:-${screens[all]}}"
  screen_wide=$(awk -v a="${mode%x*}" -v s="$scale" 'BEGIN { print int(a / s) }') screen_high=$(awk -v a="${mode#*x}" -v s="$scale" 'BEGIN { print int(a / s) }')
  printf '[general]\nxwayland = false\nautostart = []\n[output.HEADLESS-1]\nmode = "%s@120"\nscale = %s\n' "$mode" "$scale" > "$shots/nested-$part.toml"
  "$root/tools/nested" -t $limit -c "$shots/nested-$part.toml" -- bash "$self" inside > "$shots/said-$part" 2>&1 || true
  echo "$part, $mode with scale $scale, $((SECONDS - start)) s"
  grep -v '^the end$' "$shots/said-$part" || true
  grep -q '^the end$' "$shots/said-$part" || { echo "  FAIL  it stopped before the end"; failed=1; }
  ! grep -q '^  FAIL' "$shots/said-$part" || failed=1
done
echo "pictures: $shots"
exit $failed
