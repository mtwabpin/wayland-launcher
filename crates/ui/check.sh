#!/usr/bin/env bash
# Does the window work? Drives it with real keys in a throwaway compositor and says ok or FAIL for each point.
#   crates/ui/check.sh [folder for screenshots]      after `tools/build`
# A package has no made-up apps and no made-up end of the connection: what needs them is skipped there.
# UI_BIN: a folder with other programs to test.
set -euo pipefail
self=$(readlink -f "${BASH_SOURCE[0]}") root=$(cd "$(dirname "$self")/../.." && pwd)
: "${TMPDIR:=/tmp}"; export bin=${UI_BIN:-$root/drops/build}; [[ -d $bin/bin ]] && bin=$bin/bin

inside() {
  umbriel msg cheatsheet-close >/dev/null 2>&1 || true
  "$root/tools/look-10" "$bin"
  # The seat needs a keyboard that stays: without one the window loses the focus after every wtype, and hides.
  wtype -s 270000 & sleep 0.2
  swaybg -i "$shots/wallpaper.png" >/dev/null 2>&1 & sleep 0.5
  if made_for_tests; then samples; else echo "  skipped  results, entries and questions that are made up: only a development build has them"; fi

  # The real program: apps from desktop entries, the socket and the command.
  # Only made-up ones: a test must not start what is installed here.
  mkdir -p "$XDG_DATA_HOME/applications"; export XDG_DATA_DIRS="$shots/none"
  printf '[Desktop Entry]\nType=Application\nName=Zebra test\nExec=touch %s/started\nActions=two;\n[Desktop Action two]\nName=Second thing\nExec=touch %s/second\n' "$shots" "$shots" > "$XDG_DATA_HOME/applications/zebra.desktop"
  "$bin/launcher-ui" --seconds 200 > "$shots/log-real" 2>&1 & pid=$!; sleep 1.5
  say "without --show it starts hidden" not mapped
  "$bin/launcher" toggle; say "toggle opens it" until_yes 3 mapped; sleep 0.4
  # Its log is empty, so there are examples: the app, a sum and commands.
  shot examples; wlrctl pointer move -9999 -9999; wlrctl pointer move 560 329; wlrctl pointer click left; sleep 0.6; shot example-clicked
  say "a click on an example starts nothing" test ! -e "$shots/started"; say "and keeps the window" mapped
  wtype -k Return; say "but its text is in the prompt: Enter opens the app" until_yes 3 test -e "$shots/started"; await 3 not mapped
  "$bin/launcher" show; await 3 mapped; sleep 0.4; wtype -k Down; sleep 0.1; wtype -k Down; sleep 0.2; shot example-chosen
  wtype -k Return; sleep 0.6; wtype -k Return; sleep 0.6; shot examples-gone
  first() { rm -f "${shots:?}/started"; wtype -k Down; sleep 0.1; wtype -k Return; sleep 0.6; wtype -k Return; sleep 0.6; }
  first; say "after the first entry in the log they are gone" test ! -e "$shots/started"
  line clear; sleep 0.6; first; say "and they come back when it is cleared" test -e "$shots/started"
  rm -f "${shots:?}/started"; "$bin/launcher" show; await 3 mapped; sleep 0.4
  wtype zebr; sleep 0.3; shot real; wtype -k Return
  say "Enter starts a real program" until_yes 3 test -e "$shots/started"
  say "and hides the window" until_yes 3 not mapped
  # Half a second after that start, its window would empty the prompt. The next one has the same text by then.
  rm -f "${shots:?}/started"; "$bin/launcher" show zebr; await 3 mapped; sleep 0.7; wtype -k Return
  say "shown again at once with the same text, it keeps the text" until_yes 3 test -e "$shots/started"; "$bin/launcher" hide; await 3 not mapped
  "$bin/launcher" show; await 3 mapped; sleep 0.3; wtype zebr; sleep 0.4; wtype -k Right; sleep 0.2; shot menu
  wtype -k Down; sleep 0.1; wtype -k Return
  say "the right arrow key lists what else an app can do, and Enter does it" until_yes 3 test -e "$shots/second"
  say "that hides the window too" until_yes 3 not mapped
  rm -f "${shots:?}/started"; "$bin/launcher" show; await 3 mapped; sleep 0.3; wtype zebr; sleep 0.4; wtype -k Right; sleep 0.1; wtype -k Left; sleep 0.1; wtype -k Return
  say "the left one goes back to the results" until_yes 3 test -e "$shots/started"; await 3 not mapped
  # Impatient: three Enters start it once.
  printf '[Desktop Entry]\nType=Application\nName=Count test\nExec=sh -c "echo x >> %s/count"\n' "$shots" > "$XDG_DATA_HOME/applications/count.desktop"
  : > "$shots/count"; sleep 0.5; "$bin/launcher" toggle; await 3 mapped; wtype 'count t'; sleep 0.4
  wtype -d 30 -k Return -k Return -k Return; await 3 not mapped; sleep 0.5
  say "three quick Enters start a program once" test "$(wc -l < "$shots/count")" = 1
  : > "$shots/count"; "$bin/launcher" toggle; await 3 mapped
  wtype 'count t' -k Return; await 3 not mapped; sleep 0.5
  say "Enter right after the last letter starts what was typed" test "$(wc -l < "$shots/count")" = 1
  "$bin/launcher" toggle; await 3 mapped; sleep 0.3
  wtype zebr; sleep 0.2; wtype -k Escape; sleep 0.3
  say "Esc with text keeps the window" mapped; shot cleared
  wtype -k Escape; say "Esc without text hides it" until_yes 3 not mapped
  "$bin/launcher" toggle; await 3 mapped; sleep 0.3
  wtype '$ echo one; echo two'; sleep 0.2; wtype -k Return; sleep 0.8
  say "a command keeps the window" mapped; shot command
  # Forty lines of characters that no font here has. Each is a box.
  local boxes='' i c; for i in {0..3999}; do printf -v c "\\U$(printf %x $((0x31388 + i)))"; boxes+=$c; ((i % 100 < 99)) || boxes+=$'\n'; done
  echo "$boxes" > "$shots/boxes"; line "\$ cat $shots/boxes"; sleep 0.8; shot boxes; line "\$ touch $shots/after-boxes"
  say "text that no font here has doesn't hold up the window" until_yes 4 test -e "$shots/after-boxes"
  "$bin/launcher" toggle; say "toggle hides it" until_yes 3 not mapped

  stop; both_ways
  stop
  "$bin/launcher-ui" --seconds 200 > "$shots/log-real" 2>&1 & pid=$!; sleep 1.5
  # The log without a mouse: down from the empty prompt.
  "$bin/launcher" show; await 3 mapped; sleep 0.4
  line '$ echo older'; sleep 0.5; line '$ echo newer'; sleep 0.5; wtype -k Down; sleep 0.2; shot log-chosen
  wtype -k Down; sleep 0.1; wtype -k Return; sleep 0.3; wtype " >> $shots/again" -k Return
  say "Enter on an entry of the log puts its line into the prompt" until_yes 3 grep -qx older "$shots/again"; sleep 0.3
  wtype -k Down; sleep 0.1; wtype -k Delete; sleep 0.4; shot log-removed; wtype -k Return; sleep 0.3; wtype " >> $shots/removed" -k Return
  say "Delete takes an entry out, and the next one is chosen" until_yes 3 grep -qx newer "$shots/removed"; sleep 0.3
  line '$ echo copy me'; sleep 0.5; wtype -k Down; sleep 0.1; wtype -M ctrl c -m ctrl; sleep 0.3; shot log-copied
  wtype "\$ echo '"; wtype -M ctrl v -m ctrl; sleep 0.2; wtype "' > $shots/copied" -k Return
  say "Ctrl+C copies it, and letters go to the prompt again" until_yes 3 grep -q 'copy me' "$shots/copied"; sleep 0.3
  line "\$ sh -c 'echo \$\$ > $shots/pid; exec sleep 41'"; await 3 test -s "$shots/pid"; sleep 0.2
  wtype -k Down; sleep 0.2; shot log-running; wtype -M ctrl c -m ctrl
  say "or stops it while it runs" until_yes 3 ended "$shots/pid"
  wtype -k Escape; sleep 0.2; say "Esc goes back to the prompt" mapped
  wtype -k Escape; say "and once more hides the window" until_yes 3 not mapped

  # A pointer that only lies there marks nothing. The newest entry of the log is there, without its time.
  entry() { grim -g '356,298 744x24' "$shots/$1.png"; }
  wlrctl pointer move -9999 -9999; "$bin/launcher" show; await 3 mapped; sleep 0.4; entry line-alone; "$bin/launcher" hide; await 3 not mapped
  wlrctl pointer move 640 310; "$bin/launcher" show; await 3 mapped; sleep 0.4; entry line-below
  say "a pointer that lies on the log marks nothing" cmp -s "$shots/line-alone.png" "$shots/line-below.png"
  wlrctl pointer move 2 0; sleep 0.1; wlrctl pointer move 2 0; sleep 0.3; entry line-moved
  say "one that moves does" not cmp -s "$shots/line-alone.png" "$shots/line-moved.png"
  wtype x -k BackSpace; sleep 0.3; entry line-typed
  say "until the next key" cmp -s "$shots/line-alone.png" "$shots/line-typed.png"
  wlrctl pointer move -9999 -9999; "$bin/launcher" hide; await 3 not mapped

  # A click outside, with the pointer on the wallpaper; one inside doesn't hide it.
  "$bin/launcher" toggle; await 3 mapped; sleep 0.4
  wlrctl pointer move -9999 -9999; wlrctl pointer move 768 150; wlrctl pointer click left; sleep 0.4
  say "a click on the panel keeps it" mapped
  wlrctl pointer move -9999 -9999; wlrctl pointer move 300 700; wlrctl pointer click left
  say "a click outside hides it" until_yes 3 not mapped

  # Whatever is typed, perhaps a password, goes to a search engine only after choosing that row or with the command. The browser is made up.
  printf '#!/bin/sh\necho "$*" >> %s/sent\n' "$shots" > "$shots/browser"; chmod +x "$shots/browser"
  printf '[Desktop Entry]\nType=Application\nName=Made-up browser\nNoDisplay=true\nExec=%s/browser %%u\nMimeType=x-scheme-handler/https;\n' "$shots" > "$XDG_DATA_HOME/applications/browser.desktop"
  rm -f "${shots:?}/sent"; sleep 0.5; "$bin/launcher" toggle; await 3 mapped; sleep 0.4
  wtype 'qq secret1'; sleep 0.4; shot web; wtype -k Return; kept "Enter alone"
  wtype 'qq secret2' -k Return; kept "Enter right after the last letter"
  quick secret3 -k Down -k Return; kept "an arrow key and Enter before the row was there"
  quick secret9 -s 100 -k Down -s 30 -k Return; kept "or before anybody can have read it"
  wtype 'qq secret4'; sleep 0.8; wtype -k Tab; sleep 0.1; wtype -k Return; kept "Tab and Enter"
  wtype 'qq secret5'; sleep 0.8; wlrctl pointer move -9999 -9999; wlrctl pointer move 768 220; wlrctl pointer move 5 3; sleep 0.2; shot web-pointer; wtype -k Return; kept "a pointer over the row and Enter"
  wtype 'qq secret6'; sleep 0.8; wtype -k Down; sleep 0.1; wtype x; sleep 0.4; shot web-letter; wtype -k Return; kept "another letter after choosing the row"
  wtype 'qq secret7'; sleep 0.8; wtype -k Next; sleep 0.1; wtype -M ctrl n -m ctrl; sleep 0.1; wtype -k Return; kept "other keys that move the choice"
  "$bin/launcher" hide; await 3 not mapped; "$bin/launcher" toggle & wtype 'qq secret8' -k Down -k Return; kept "all of that while the window opens"
  "$bin/launcher" show; await 3 mapped; sleep 0.3; wtype -k Escape; sleep 0.2; "$bin/launcher" show; await 3 mapped; sleep 0.3
  wtype 'zeb'; sleep 0.4; wtype -k Down; sleep 0.1; shot web-second; wtype -k Escape; sleep 0.2
  wtype 'qq words1'; sleep 0.8; wtype -k Down; sleep 0.1; shot web-chosen; wtype -k Return
  say "the arrow key and Enter search the web" until_yes 3 grep -q 'words1$' "$shots/sent"; await 3 not mapped
  "$bin/launcher" show; await 3 mapped; sleep 0.3; wtype 'qq words2'; sleep 0.8
  wlrctl pointer move -9999 -9999; wlrctl pointer move 768 220; wlrctl pointer click left
  say "so does a click" until_yes 3 grep -q 'words2$' "$shots/sent"
  "$bin/launcher" show; await 3 mapped; sleep 0.3; wtype 'web words3' -k Return
  say "and the command" until_yes 3 grep -q 'words3$' "$shots/sent"
  "$bin/launcher" hide

  # A program that opens a window gets the focus, although another one is there.
  printf '[Desktop Entry]\nType=Application\nName=Quagga test\nExec=foot -c /dev/null --app-id quagga sleep 6\n' > "$XDG_DATA_HOME/applications/quagga.desktop"
  foot -c /dev/null --app-id other sleep 60 2>/dev/null & sleep 1
  "$bin/launcher" toggle; await 3 mapped; wtype quagg; wtype -k Return
  say "the started program opens" until_yes 5 window quagga; sleep 0.3
  umbriel windows > "$shots/windows"

  # Settings, while it runs.
  mkdir -p "$XDG_CONFIG_HOME/launcher"; printf 'theme = "gruvbox-light"\nglass = 0.3\nresults = 3\n' > "$XDG_CONFIG_HOME/launcher/config.toml"; "$root/tools/look-10" "$bin"
  sleep 1; "$bin/launcher" toggle; await 3 mapped; sleep 0.4; shot light; wtype e; sleep 0.4; shot light-results
  say "a light theme, set while it runs, and it still takes keys" mapped
  "$bin/launcher" hide
  "$bin/launcher" quit; sleep 0.8; say "quit ends it" not kill -0 $pid

  # Started by the command from a shell that holds a lock and ignores its children.
  (trap '' CHLD; exec 9> "$shots/lock"; flock 9; "$bin/launcher" toggle); await 5 mapped
  say "the launcher doesn't keep the lock of the shell that started it" flock -n "$shots/lock" true
  "$bin/launcher" quit; sleep 0.8

  if made_for_tests; then lost; else echo "  skipped  the end of the connection to the compositor: only a development build can make one up"; fi
}
samples() {
  "$bin/launcher-ui" --seconds 40 --show --sample "$shots/icons" > "$shots/log" 2>&1 & pid=$!
  await 10 mapped; sleep 0.6; shot home
  say "the window opens" mapped
  wtype fi; sleep 0.3; shot results
  wtype -k Down; sleep 0.1; wtype -k Return; sleep 0.6
  say "Down and Enter open the second result, with a token" grep -qE '^activated Files with a token of [1-9]' "$shots/log"
  say "then the window hides" not mapped
  say "hidden, it still runs" kill -0 $pid
  say "hidden, it needs no processor time: $(cpu 2) ms in 2 s" test "$(cpu 2)" -lt 5

  # The log, with every kind of block, a long one, and stopping.
  stop; start "$shots/log-sample" --show --sample "$shots/icons"
  line '$ everything'; sleep 0.5; shot everything
  wtype -k Down; sleep 0.1; wtype -k Tab; sleep 0.2; shot log-item; wtype -k Return
  say "Tab reaches what is in an entry, and Enter opens it" until_yes 3 grep -q '^activated' "$shots/log-sample"
  stop; start "$shots/log-sample" --show --sample "$shots/icons"
  line '$ many'; sleep 1.5; shot many
  wtype -k Next; sleep 0.3; shot many-down
  wtype -k Up; sleep 0.2; wtype -k Up; sleep 0.3; shot recalled; wtype -k Escape
  line '$ wait'; sleep 0.4; shot running; wtype -M ctrl c -m ctrl; sleep 0.3
  say "Ctrl+C stops the running command" grep -q '^stopped true' "$shots/log-sample"
  line '12 * 7.5'; sleep 0.4; shot answer
  wtype o; sleep 0.3; wtype -k Down; sleep 0.2; shot down1; wtype -k Down; sleep 0.2; shot many-results; wtype -k Escape; sleep 0.2
  wtype -k Tab -k Tab; sleep 0.2; shot pin; wtype -k Return
  say "Tab chooses a pinned app and Enter opens it" until_yes 3 grep -q '^activated Terminal' "$shots/log-sample"

  # A question before something that can't be undone, which the sample puts into the prompt after "off". And a result that isn't chosen by itself.
  stop; start "$shots/log-careful" --show --sample "$shots/icons"
  wtype off -k Return -k Return; sleep 1; shot question
  say "two quick Enters ask, but don't answer" asked; wtype -k Escape; sleep 0.2
  wtype off -P Return -s 1500 -p Return; sleep 0.2
  say "nor does one that is held down" asked; wtype -k Return
  say "one after reading does" until_yes 3 grep -qx 'ran off now' "$shots/log-careful"; sleep 0.3
  wtype hand; sleep 0.4; shot by-hand; wtype -k Return; sleep 0.4
  say "a result that fits only somehow isn't chosen by itself" not grep -q '^activated By hand' "$shots/log-careful"
  wtype hand; sleep 0.4; wtype -k Down; sleep 0.1; wtype -k Return
  say "but the arrow key can choose it" until_yes 3 grep -q '^activated By hand' "$shots/log-careful"

  stop
}
lost() {
  # When the compositor is gone, that is an error for whoever started us, and not a crash. Everything is saved and cleaned up before.
  "$bin/launcher-ui" --seconds 20 --show --lose 4 2> "$shots/lost" & pid=$!; await 3 mapped; sleep 0.3
  wtype '$ echo kept' -k Return; sleep 0.3
  code=0; wait $pid || code=$?; say "an end of the connection ends it with an error" test $code = 1
  say "and says so" grep -q 'connection to the compositor has ended' "$shots/lost"
  say "and the log is kept" grep -rq 'echo kept' "$XDG_STATE_HOME"
}
# Not so in a package.
made_for_tests() { ("$bin/launcher-ui" --sample 2>&1 || true) | grep -q 'needs a value'; }

# Also when it has ended by itself, which is for the checks to say.
stop() { kill $pid 2>/dev/null || true; wait $pid 2>/dev/null || true; }
start() { local log=$1; shift; "$bin/launcher-ui" --seconds 40 "$@" > "$log" 2>&1 & pid=$!; await 10 mapped; sleep 0.5; }
line() { wtype "$1"; sleep 0.2; wtype -k Return; }
# Milliseconds until a command has run that is typed now, whatever is in the prompt.
answer() {
  local from=${EPOCHREALTIME/./}; rm -f "${shots:?}/answered"
  wtype -M ctrl a -m ctrl -k BackSpace; wtype "\$ touch $shots/answered"; wtype -k Return
  until_yes 15 test -e "$shots/answered" || true; echo $(((${EPOCHREALTIME/./} - from) / 1000))
}
# How many bright dots the log has with this text alone in it.
ink() {
  printf -- "$1" > "$shots/ink"; line clear; sleep 0.4; line "\$ cat $shots/ink"; sleep 0.6; shot "$2"
  magick "$shots/$2.png" -crop 900x500+460+320 +repage -colorspace gray -threshold 50% -format '%[fx:round(mean*w*h)]' info:
}
# Text that is read from the left and from the right.
both_ways() {
  start "$shots/log-both" --show; sleep 0.3
  # A number at the start of a line from the right is drawn: with it there is more ink, nearly as much as with a sign before it.
  local word number sign hebrew='\u05e9\u05dc\u05d5\u05dd'
  word=$(ink "$hebrew" word); number=$(ink "12:30 $hebrew" number); sign=$(ink "- 12:30 $hebrew" sign)
  say "a number before a word from the right is drawn: $word, $number and $sign dots" test $(((number - word) * 3)) -gt $(((sign - word) * 2)) -a "$sign" -gt "$word"
  # One letter of each kind in turns, in one long line.
  local i c both='' took; for i in {0..26}; do printf -v c "a\\U$(printf %x $((0x5d0 + i)))"; both+=$c; done
  timeout 20 "$bin/launcher" run "echo $(printf "$both%.0s" {1..371})" >/dev/null 2>&1 || true; took=$(answer)
  say "20,000 letters in both directions in a line of the log: the next command has run after $took ms" test "$took" -lt 2500; shot both-log
  printf "$both%.0s" {1..741} | wl-copy; wtype -M ctrl v -m ctrl; took=$(answer)
  say "40,000 in the prompt: after $took ms" test "$took" -lt 2500
  say "and it is still the same program" kill -0 $pid
}
mapped() { umbriel layers 2>/dev/null | cut -f2,4 | grep -qx $'launcher\tyes'; }
not() { ! "$@"; }
asked() { grep -qx 'ran off' "$shots/log-careful" && ! grep -qx 'ran off now' "$shots/log-careful"; }
ended() { local p; p=$(cat "$1") && [[ $p =~ ^[0-9]+$ ]] && ! kill -0 "$p"; }
# Types it with the keys after it in one go. The row counts from 250 ms after it was drawn, so a round that took longer says nothing.
quick() {
  local i from
  for ((i = 0; i < 10; i++)); do
    from=${EPOCHREALTIME/./}; wtype "qq $1" "${@:2}"; ((${EPOCHREALTIME/./} - from >= 240000)) || return 0
    sleep 0.5; rm -f "${shots:?}/sent"; "$bin/launcher" show; wtype -k Escape; sleep 0.2; "$bin/launcher" show; await 3 mapped; sleep 0.3
  done
  echo "  skip  the computer is too busy to type quickly"
}
kept() { sleep 0.6; say "nothing goes to the web: $1" test ! -e "$shots/sent"; rm -f "${shots:?}/sent"; }
window() { umbriel windows 2>/dev/null | grep -q "$1"; }
until_yes() { local i; for ((i = 0; i < $1 * 20; i++)); do "${@:2}" && return; sleep 0.05; done; return 1; }
await() { until_yes "$@" || echo "  FAIL  waited $1 s in vain for: ${*:2}"; } # When it is no point of its own.
say() { local text=$1; shift; if "$@" >/dev/null 2>&1; then echo "  ok    $text"; else echo "  FAIL  $text"; fi; }
shot() { grim "$shots/$1.png"; }
cpu() { # milliseconds of processor time in so many seconds
  local a b; a=$(awk '{ s += $1 } END { print s }' /proc/$pid/task/*/schedstat); sleep "$1"
  b=$(awk '{ s += $1 } END { print s }' /proc/$pid/task/*/schedstat); echo $(((b - a) / 1000000))
}

if [[ ${1:-} == inside ]]; then
  # It types and clicks, so never on a real screen.
  [[ ${XDG_RUNTIME_DIR:-} == */nested.*/run ]] || { echo "only inside tools/nested" >&2; exit 2; }
  inside; echo "the end"; exit
fi

export shots; shots=$(realpath -m "${1:-$TMPDIR/ui-check}"); mkdir -p "$shots/icons"; rm -f "${shots:?}"/{started,second,again,removed,copied,pid,after-boxes}
magick -size 1920x1080 gradient:'#3a6ea5-#d9a441' \( -size 24x24 xc:black -fill white -draw 'rectangle 0,0 11,11 rectangle 12,12 23,23' -write mpr:t +delete -size 1920x1080 tile:mpr:t \) \
  -compose blend -define compose:args=45 -composite -depth 8 "$shots/wallpaper.png"
magick -size 256x256 radial-gradient:orange-red "$shots/icons/Firefox.png"
echo '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect x="4" y="12" width="56" height="42" rx="6" fill="#2563a8"/><path d="M4 24h56" stroke="#fff" stroke-width="3"/></svg>' > "$shots/icons/Files.svg"
printf '[general]\nxwayland = false\nautostart = []\n[appearance.blur]\nenabled = true\nclient_requests = true\n[output.HEADLESS-1]\nmode = "1920x1080@120"\nscale = 1.25\n' > "$shots/nested.toml"
"$root/tools/nested" -t 270 -c "$shots/nested.toml" -- bash "$self" inside > "$shots/said" 2>&1 || true
grep -v '^the end$' "$shots/said" || true
grep -q '^the end$' "$shots/said" || { echo "  FAIL  it stopped before the end"; exit 1; }
echo "screenshots: $shots"
! grep -q FAIL "$shots/said"
