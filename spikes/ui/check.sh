#!/usr/bin/env bash
# Does everything work? Drives both backends with real key, pointer and input method events in a headless compositor,
# says ok or FAIL for each point, and leaves screenshots to look at.
#   ./check.sh [folder for screenshots]
# UI_BIN=target/release uses binaries built by hand instead of the Nix package.
set -euo pipefail
self=$(readlink -f "${BASH_SOURCE[0]}")
source "$(dirname "$self")/test/lib.sh"

# ---------- inside the compositor ----------

pid= log=
start() { # name, flags: starts the panel and waits for its first frame
  local name=$1; shift
  log=$shots/$b-$name.log; : > "$log"
  "$UI_BIN/ui-$b" --seconds 25 "$@" >> "$log" 2>&1 & pid=$!
  local i; for i in $(seq 100); do grep -q '^window' "$log" && break; sleep 0.05; done; sleep 0.4
}
stop() { kill $pid 2>/dev/null || true; wait $pid 2>/dev/null || true; sleep 0.2; }
mark() { echo "-- $*" >> "$log"; }
since() { sed -n "/^-- $1\$/,/^-- /p" "$log"; } # what happened after a mark, up to the next one
say() { # text, command...: runs the command and reports
  local text=$1; shift
  if "$@" >/dev/null 2>&1; then printf '  ok    %-9s %s\n' "$b" "$text"; else printf '  FAIL  %-9s %s\n' "$b" "$text"; fi
}
saw() { grep -qF -- "$2" <(since "$1"); }
until_seen() { local i; for i in $(seq 200); do grep -q "$1" "$2" && return; sleep 0.05; done; } # gives up after 10 s
gone() { ! kill -0 "$pid"; }
at_least() { awk -v a="$1" -v b="$2" 'BEGIN { exit !(a >= b) }'; }
within() { awk -v a="$1" -v b="$2" -v d="$3" 'BEGIN { x = a - b; if (x < 0) x = -x; exit !(x <= d) }'; }
shot() { grim "$shots/$b-$1.png"; }
contrast() { magick "$1" -crop "$2" +repage -colorspace Gray -format '%[fx:standard_deviation*255]' info:; }
point() { "$kit" pointer 1920 1080 "$@"; }

in_check() {
  b=$1
  settle; swaybg -i "$shots/wallpaper.png" >/dev/null 2>&1 &
  wtype -s 90000 & "$kit" pointer 1920 1080 wait:90000 &
  sleep 0.5; grim "$shots/$b-empty.png"

  start blur --glass 30 --steady; shot blur-on; stop
  start noblur --glass 30 --steady --no-blur; shot blur-off; stop
  local spot=400x14+900+263 none off on out_on out_off
  none=$(contrast "$shots/$b-empty.png" $spot) off=$(contrast "$shots/$b-blur-off.png" $spot) on=$(contrast "$shots/$b-blur-on.png" $spot)
  say "blur: contrast behind the glass is $none bare, $off without blur, $on with" at_least "$off" "$(awk -v x="$on" 'BEGIN { print x * 8 }')"
  # Two pixels off the curve but inside its square: a blurred rectangle would change them.
  out_on=$(magick "$shots/$b-blur-on.png" -crop 2x2+541+231 +repage -format '%[fx:mean*255]' info:)
  out_off=$(magick "$shots/$b-blur-off.png" -crop 2x2+541+231 +repage -format '%[fx:mean*255]' info:)
  say "blur keeps to the rounded corner: just outside it, brightness $out_on with blur, $out_off without" within "$out_on" "$out_off" 2

  start type --keyboard exclusive --steady
  mark typing; wtype 'hello 123 ñé'; sleep 0.3; shot typing
  say "typing arrives in the prompt" saw typing 'input "hello 123 ñé"'
  mark enter; wtype -k Return; sleep 0.2; say "Enter adds a line to the log" saw enter 'enter "hello 123 ñé"'
  mark escape; wtype -k Escape; sleep 0.6; say "Escape closes it and the process ends" gone

  "$kit" ime 500 > "$shots/$b-ime.txt" & local ime=$!
  start ime --steady; mark ime
  until_seen 'preedit "にほん"' "$shots/$b-ime.txt"; sleep 0.25; shot ime-preedit
  until_seen commit "$shots/$b-ime.txt"; sleep 0.25; shot ime-commit
  wait $ime || true; wtype -k Return; sleep 0.2
  say "input method: committed text lands, a cancelled one leaves nothing" saw ime 'enter "日本"'
  say "input method: the compositor knows the caret, $(sed -n 's/ime rectangle //p' "$shots/$b-ime.txt")" grep -q 'cursor rectangle' "$shots/$b-ime.txt"
  stop

  start menus --steady
  mark menu keys; point click:1156,832 wait:350; shot menu; wtype -k Down -k Down -k Return; sleep 0.3
  say "Kit menu: opens, arrow keys and Enter choose" saw "menu keys" "menu item 2 chosen"
  mark menu outside; point click:1156,832 wait:300 click:700,700 wait:250; wtype x; sleep 0.2
  say "Kit menu: a click outside closes it and typing goes to the prompt" saw "menu outside" 'input "x"'
  mark context; point right:900,680 wait:350; shot context-menu; point click:930,740 wait:250
  say "Kit context menu: the pointer chooses" saw context "chosen"
  mark popover; point click:1223,832 wait:400; shot popover; wtype -k Escape; sleep 0.3
  say "Kit popover: opens, Escape closes only the popover" saw popover "popover open=false"
  # The panel ends 20 px from the edge of its window, at 870. A popover of 680 px can only be whole outside of it.
  local below; below=$(compare -metric AE "$shots/$b-popover.png" "$shots/$b-menu.png" -crop 600x14+600+895 +repage null: 2>&1 | awk '{ print int($1) }' || true)
  if ((below > 100)); then echo "        $b: a popover larger than the window is shown whole"; else echo "        $b: a popover larger than the window is cut off"; fi
  mark native; point click:1314,832 wait:500; wtype -k Down -k Down; sleep 0.2; shot native-popup; wtype -k Return; sleep 0.3
  say "own xdg_popup outside the window: keys choose" saw native "native popup item 2 chosen"
  mark native pointer; point click:1314,832 wait:500 click:1330,600 wait:300
  say "own xdg_popup outside the window: the pointer chooses" saw "native pointer" "native popup item 9 chosen"
  stop

  start fit --fit; for i in 1 2 3 4; do sleep 0.45; grim -g "500,150 940x780" "$shots/$b-fit-$i.png"; sleep 0.45; done; stop
  echo "the end"
}

in_scaled() { # the owner's scale
  settle; local size expect at
  for b in standard fast; do
    [[ $b == standard ]] && start scale125 --screen 1536x864 --steady || start scale125 --steady
    shot scale125; stop
    at=$(magick "$shots/$b-scale125.png" -fuzz 3% -trim -format '%w %h %X %Y' info:); expect="1050 775 +435 +153"
    say "scale 1.25: the panel is $at, should be $expect screen pixels" test "$at" = "$expect"
  done
  echo "the end"
}

if [[ ${1:-} == inside ]]; then shift; "in_$1" "${@:2}"; exit; fi

# ---------- outside ----------

export shots; shots=$(realpath -m "${1:-$TMPDIR/ui-check}"); mkdir -p "$shots"
# A test background only: the panel itself has nothing to do with it.
command -v swaybg >/dev/null || PATH=$(nix build --no-link --print-out-paths nixpkgs#swaybg)/bin:$PATH
export PATH
magick -size 1920x1080 gradient:'#3a6ea5-#d9a441' \( -size 24x24 xc:black -fill white -draw 'rectangle 0,0 11,11 rectangle 12,12 23,23' -write mpr:t +delete -size 1920x1080 tile:mpr:t \) \
  -compose blend -define compose:args=45 -composite -depth 8 "$shots/wallpaper.png"
for b in standard fast; do nested nested 90 check $b > "$shots/$b.txt" 2>&1 & done
nested scaled 30 scaled > "$shots/scaled.txt" 2>&1 & wait
for part in standard fast scaled; do
  # A script that dies half way must not look like a pass.
  if grep -q '^the end$' "$shots/$part.txt"; then sed -i '/^the end$/d' "$shots/$part.txt"; else echo "  FAIL  $part stopped before the end" >> "$shots/$part.txt"; fi
done
cat "$shots"/{standard,fast,scaled}.txt
echo "screenshots: $shots"
! grep -q FAIL "$shots"/{standard,fast,scaled}.txt
