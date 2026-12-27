#!/usr/bin/env bash
# Does the page for an update of a plugin work in a real window? The real program with a made-up list of plugins and a web server on this computer
# (samples/catalogue.py), driven with real keys in a throwaway compositor. Says ok or FAIL for each point, and asks nothing on the internet.
#   crates/ui/catalogue.sh [folder for screenshots]
# UI_BIN: a folder with the four programs. `launcher-ui` must be made with `--features testing`, which no drop is: only then it takes another list.
set -euo pipefail
self=$(readlink -f "${BASH_SOURCE[0]}") root=$(cd "$(dirname "$self")/../.." && pwd)
: "${TMPDIR:=/tmp}"; export bin=${UI_BIN:-$root/drops/build}; [[ -d $bin/bin ]] && bin=$bin/bin
limit=100

inside() {
  umbriel msg cheatsheet-close >/dev/null 2>&1 || true
  "$root/tools/look-10" "$bin"
  # The seat needs a keyboard that stays: without one the window loses the focus after every wtype, and hides.
  wtype -s $((limit * 1000)) & sleep 0.2
  swaybg -c '#5a7a6a' >/dev/null 2>&1 & sleep 0.3
  export XDG_DATA_DIRS="$shots/none"; plugins=$XDG_DATA_HOME/launcher/plugins tide=planted-tide atlas=planted-atlas
  python3 -I "$root/crates/ui/samples/catalogue.py" "$shots" & until_yes 5 test -e "$shots/web"

  start 1
  line "plugin get $tide"; await 5 page_is_there; shot get
  wtype -k Return; sleep 0.4; shot get-enter; say "it is there, but Enter alone doesn't let it run" eval 'has $tide six && not says "high at six"'
  allow; say "Allow does" until_yes 3 says "high at six"; shot runs-1
  line "plugin get $atlas"; await 5 page_is_there; allow; await 3 has $atlas "one map"

  # A newer launcher comes with a newer list.
  start 2
  line "plugin update"; sleep 0.6; shot news
  say "looking for news asks nobody" not grep -q /2222 "$shots/asked"
  line "plugin update $tide"; await 5 page_is_there; sleep 0.3; shot update
  wtype -k Return -k space -k Return; sleep 0.4; say "what is typed on does nothing to it" has $tide 'high = "six"'
  wtype -k Escape; sleep 0.4; say "Esc leaves the old one" has $tide 'high = "six"'
  line "plugin update $tide"; await 5 page_is_there; allow 2 # It wants to ask a website, and to open links.
  say "Update puts the new one in its place" until_yes 3 has $tide 'high = "seven"'; sleep 0.4; shot updated
  say "and keeps the old one" grep -q 'high = "six"' "$plugins/.before/$tide/$tide.lua"
  say "which runs" says "high at seven"
  line "plugin update $tide back"; await 5 page_is_there; sleep 0.3; shot back; allow
  say "back brings the old one" until_yes 3 says "high at six"

  # Nine thousand new lines, in parts.
  line "plugin update $atlas"; local from; from=$(date +%s%N); await 5 page_is_there
  echo "        (a long one is there after $((($(date +%s%N) - from) / 1000000)) ms)"; sleep 0.3; shot long
  sleep 0.6 # A page that asks hears no key in its first half second.
  wtype -M ctrl -k Tab -m ctrl; sleep 0.4; shot long-2; say "Ctrl Tab shows the next part" not same long long-2
  wtype -M ctrl -M shift -k Tab -m shift -m ctrl; sleep 0.4; say "the wheel goes to its end" bottom long-wheel
  say "it needs no processor time while nothing changes: $(cpu 2) ms in 2 s" test "$(cpu 2)" -lt 5
  echo "        (the window has $(memory) MB)"
  say "its title isn't cut: the parts are on a line of their own" plain long 280x36+1160+172
  # An arrow goes to what is in sight at the end. Tab goes on to the form, and brings it into view.
  wtype -k Tab; sleep 0.2; wtype -k Tab; sleep 0.8; shot long-allow; wtype -k Return; say "and a long one can be agreed to as well" until_yes 3 has $atlas "many maps"
  sleep 0.5; say "nothing is left over" test "$(find "$plugins/.new" -mindepth 1 2>/dev/null | wc -l)" = 0
  "$bin/launcher" quit; wait $pid 2>/dev/null || true
  echo "the end"
}

start() { # with which list
  if [[ -n ${pid:-} ]]; then "$bin/launcher" quit; wait "$pid" 2>/dev/null || true; fi
  MADE_UP_LIST="$shots/list-$1.json" MADE_UP_WEB=$(< "$shots/web") "$bin/launcher-ui" --seconds 60 --show >> "$shots/log" 2>&1 & pid=$!
  await 10 mapped; sleep 0.6; shot prompt
}
line() { wtype "$1"; sleep 0.3; wtype -k Return; }
# Nothing has the focus at first, and for half a second the page takes no key. Down goes through its switches, then comes its button, which takes a pause.
allow() { local i; sleep 0.8; for ((i = 0; i <= ${1:-0}; i++)); do wtype -k Down; sleep 0.05; done; sleep 0.8; shot allow; wtype -k Return; }
says() { "$bin/launcher" run --wait planted-tide 2>&1 | grep -qF "$1"; }
has() { grep -qF "$2" "$plugins/$1/$1.lua"; }
page_is_there() { shot now; not cmp -s <(top prompt) <(top now); }
top() { magick "$shots/$1.png" -crop 900x60+460+175 +repage rgb:-; } # The title of a page, or the prompt.
plain() { test "$(magick "$shots/$1.png" -crop "$2" +repage -format %k info:)" -lt 9; } # Nothing is there: letters have far more colours.
same() { cmp -s <(middle "$1") <(middle "$2"); }
middle() { magick "$shots/$1.png" -crop 900x500+460+260 +repage rgb:-; }
wheel() { wlrctl pointer move -9999 -9999; wlrctl pointer move 768 400; wlrctl pointer scroll "$1" 0; sleep 0.4; }
bottom() { # Until the wheel changes nothing any more. Whether the last line is there has to be seen in the picture
  local i; shot "$1"; for ((i = 0; i < 25; i++)); do mv "$shots/$1.png" "$shots/last.png"; wheel 999; shot "$1"; same last "$1" && break; done
  ((i > 0 && i < 25))
}
mapped() { umbriel layers 2>/dev/null | cut -f2,4 | grep -qx $'launcher\tyes'; }
memory() { awk '/^VmRSS/ { print int($2 / 1024) }' "/proc/$pid/status"; }
not() { ! "$@"; }
until_yes() { local i; for ((i = 0; i < $1 * 20; i++)); do "${@:2}" && return; sleep 0.05; done; return 1; }
await() { until_yes "$@" || echo "  FAIL  waited $1 s in vain for: ${*:2}"; }
say() { local text=$1; shift; if "$@" >/dev/null 2>&1; then echo "  ok    $text"; else echo "  FAIL  $text"; fi; }
shot() { grim "$shots/$1.png"; }
cpu() { # milliseconds of processor time in so many seconds
  local a b; a=$(awk '{ s += $1 } END { print s }' /proc/$pid/task/*/schedstat); sleep "$1"
  b=$(awk '{ s += $1 } END { print s }' /proc/$pid/task/*/schedstat); echo $(((b - a) / 1000000))
}

if [[ ${1:-} == inside ]]; then inside; exit; fi

grep -qa MADE_UP_LIST "$bin/launcher-ui" || { echo "skipped: this launcher-ui isn't made with --features testing, and so knows only the real list"; exit 0; }
export shots; shots=$(realpath -m "${1:-$TMPDIR/ui-catalogue}"); mkdir -p "$shots"; rm -f "$shots"/{web,asked,log}
printf '[general]\nxwayland = false\nautostart = []\n[output.HEADLESS-1]\nmode = "1920x1080@120"\nscale = 1.25\n' > "$shots/nested.toml"
said=$shots/said; "$root/tools/nested" -t $limit -c "$shots/nested.toml" -- bash "$self" inside > "$said" 2>&1 || true
grep -v '^the end$' "$said" || true
grep -q '^the end$' "$said" || { echo "  FAIL  it stopped before the end"; exit 1; }
! grep -q '^  FAIL' "$said"
