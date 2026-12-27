#!/usr/bin/env bash
# Does every click reach the window? The surface that notices a click beside it is made by another thread, and must never lie above it. Here that
# thread gets only what is left of a busy processor, so that the wrong order, if there is one, comes each time and not one time in twenty.
#   crates/ui/clicks.sh [folder for screenshots]      after `tools/build`, about five minutes
# The kind "again" also passes with `drop-7`, so it says nothing about the fault that `drop-7.1` repaired, a window that is replaced while it opens.
# `ONLY=replaced crates/ui/keys.sh` is the test for that one.
# UI_BIN: a folder with other programs to test. ROUNDS: how often each, 10 if it isn't set. KINDS: only these of "key text quick again asks page".
# SLOW=no: without the busy processor. TRACE=yes: log-real says what the launcher does and who hears which key, and with
# TRACE=all also what it and the compositor say to each other, which takes time and so changes what happens.
set -euo pipefail
self=$(readlink -f "${BASH_SOURCE[0]}") root=$(cd "$(dirname "$self")/../.." && pwd)
: "${TMPDIR:=/tmp}"; export bin=${UI_BIN:-$root/drops/build} rounds=${ROUNDS:-10} kinds=${KINDS:-key text quick again asks page}; [[ -d $bin/bin ]] && bin=$bin/bin

ALLOW=460 NOT=535 title="370,140 500x50" # Where these are in the questions for "one" and "two".
inside() {
  umbriel msg cheatsheet-close >/dev/null 2>&1 || true
  "$root/tools/look-10" "$bin"
  # The seat needs a keyboard that stays: without one the window loses the focus after every wtype, and hides.
  wtype -s 470000 & sleep 0.2
  swaybg -c '#5a7a6a' >/dev/null 2>&1 & sleep 0.3
  cpu=$(taskset -cp $$ | sed 's/.*[-,: ]//')
  local busy=(); for _ in 1 2 3; do taskset -c "$cpu" timeout 470 bash -c 'while :; do :; done' & busy+=($!); done
  # `timeout` has a group of its own, so they would outlive the compositor.
  trap "kill ${busy[*]} 2> /dev/null || true" EXIT

  # The program below, which must not get what is typed here.
  foot -c /dev/null sh -c "cat > $shots/below" 2>/dev/null & until_yes 10 eval 'umbriel windows | grep -q foot'

  mkdir -p "$XDG_DATA_HOME/applications"; export XDG_DATA_DIRS="$shots/none"
  printf '[Desktop Entry]\nType=Application\nName=Zebra test\nExec=touch %s/started\n' "$shots" > "$XDG_DATA_HOME/applications/zebra.desktop"
  local trace=(env); [[ -z ${TRACE:-} ]] || trace+=(LAUNCHER_TRACE=keys); [[ ${TRACE:-} != all ]] || trace+=(WAYLAND_DEBUG=1 WAYLAND_DEBUG_THREAD_ID=1)
  "${trace[@]}" "$bin/launcher-ui" --seconds 440 >> "$shots/log-real" 2>&1 & pid=$!; sleep 1.5
  "$bin/launcher" show; await 3 mapped; sleep 0.3; click 300 700; say "a click beside it hides it" until_yes 2 not mapped
  slow
  many key "opened by its key" row launcher toggle
  many text "opened with a text" row launcher show ze
  many quick "shown, hidden and shown at once" row thrice
  many again "hidden and shown at once, sooner or later after it was opened" row again
  [[ " $kinds " != *" asks "* ]] || { asks; at_once; busy; }
  # The word shows that the program below is there and listens. Without it, an empty file would say nothing.
  wtype end -k Return; until_yes 5 grep -qa 'end$' "$shots/below" || true
  say "nothing that was typed went to the program below" test "$(tr -d '\0\n' < "$shots/below")" = end
  # Its thread is starved, so it may not answer in time. That is no fault of the launcher, and the next part must run anyway.
  "$bin/launcher" quit >/dev/null 2>&1 || true
  until_yes 2 not kill -0 $pid 2>/dev/null || kill -KILL $pid; wait $pid 2>/dev/null || true

  if [[ " $kinds " == *" page "* ]] && ! made_for_tests; then echo "  skipped  a page that opens by itself: only a development build has one"
  else many page "a page that opens by itself" page; fi
  if [[ " $kinds " == *" asks "* ]] && made_for_tests; then edge; fi
}
# Not so in a package.
made_for_tests() { ("$bin/launcher-ui" --sample 2>&1 || true) | grep -q 'needs a value'; }

# The thread `keys` of our program.
slow() {
  [[ ${SLOW:-} != no ]] || return 0
  local t; t=$(grep -lx keys /proc/$pid/task/*/comm | cut -d/ -f5)
  taskset -cp "$cpu" "$t" >/dev/null && chrt -i -p 0 "$t" || echo "  FAIL  that thread can't be slowed down"
}
many() { # which kind, what to say, and how one round goes
  [[ " $kinds " == *" $1 "* ]] || return 0
  local kind=$1 text=$2 lost=0 i; shift 2
  for ((i = 1; i <= rounds; i++)); do "$@" || lost=$((lost + 1)); done
  say "$text, $lost of $rounds clicks are lost" test $lost = 0
}
row() { # A click on the first result starts it.
  # Not at once: half a second after a program was started, the launcher empties a prompt that still has the same text.
  sleep 0.5; rm -f "${shots:?}/started"; note "$kind, round $i"; "$@"; await 3 mapped; sleep 0.2
  [[ $* == *ze ]] || wtype ze; sleep 0.3; note click; click 768 220; until_yes 1 test -e "$shots/started" || { note lost; shot "lost-$kind-$i"; "$bin/launcher" hide; await 3 not mapped; return 1; }
  await 3 not mapped
}
note() { [[ -z ${TRACE:-} ]] || echo "===== $*" >> "$shots/log-real"; }
launcher() { "$bin/launcher" "$@"; }
thrice() { local i all=(); for i in 1 2 3; do launcher toggle & all+=($!); done; wait "${all[@]}"; }
again() { launcher toggle; sleep "$(printf 0.%03d $((i * 30 % 1000)))"; launcher toggle & local first=$!; launcher toggle; wait $first; }
page() {
  local log="$shots/page-$i.log"; "$bin/launcher-ui" --seconds 30 --show --sample "$shots" > "$log" 2>&1 & pid=$!; await 10 mapped; sleep 0.3; slow
  wtype 'later page permissions'; sleep 0.2; wtype -k Return; await 3 not mapped; await 4 mapped; sleep 0.9
  # The first click may only take the page, because it has come late. One that hides the window is lost.
  local good=0; click 404 436; agreed || { mapped && click 404 436 && agreed; } || { good=1; shot "lost-$kind-$i"; }
  kill $pid; wait $pid 2>/dev/null || true; return $good
}
# The launcher's question for a plugin. Its "Allow" counts only when for half a second nothing was pressed and nothing has moved. Three made-up plugins:
# the question for "long" has to be scrolled, those for "one" and "two" are alike.
asks() { # what to say about the computer
  local id gap key on=${1:-} why='Because it is needed for what this plugin does, and that takes a few words to say so that this has more than one line of text'
  for id in long one two; do
    mkdir -p "$shots/$id"; echo "command('$id', function() return 'it runs' end)" > "$shots/$id/main.lua"
    printf 'id = "%s"\nname = "%s"\nversion = "1.0"\napi = 1\nmain = "main.lua"\n[[command]]\nname = "%s"\nabout = "Says that it runs"\n' $id $id $id > "$shots/$id/plugin.toml"
    printf '[permissions]\nnotify = { why = "%s" }\ncopy = { why = "%s" }\n' "$why" "$why" >> "$shots/$id/plugin.toml"
  done
  printf 'internet = { hosts = ["example.org"], why = "%s" }\nexec = { programs = ["echo"], why = "%s" }\n' "$why" "$why" >> "$shots/long/plugin.toml"
  for id in open commands lists; do echo "$id = { why = \"$why\" }" >> "$shots/long/plugin.toml"; done
  [[ -n $on ]] || rm -f "${shots:?}"/{at,title}-*.ppm

  # The last switch is in sight and "Allow" below the edge. The first click must not bring it to where the mouse is.
  low; click 420 592; sleep 0.8; shot "switched$on"; say "a click on the last switch switches it$on" not shows switch; no
  for gap in 0.08 0.25 0.4; do
    low; click 420 592; sleep $gap; wlrctl pointer click left; sleep 0.8; shot "twice$on-$gap"
    say "two clicks on the last switch, $gap s apart, agree to nothing$on" not runs long; no
  done

  for key in "60 Return" "150 Return" "400 Return" "150 space"; do
    forget one; ask one; wtype -k Tab; sleep 0.6; wtype -k Return -s ${key% *} -k ${key#* }; sleep 0.5; shot "enter$on-$key"
    say "Enter on a switch and ${key#* } after ${key% *} ms agree to nothing$on" not runs one
    [[ $key = *space ]] || no
  done
  sleep 0.8; wtype -k Return; sleep 0.5; say "one Enter after a pause agrees$on" runs one; no

  # Clicks that go on where "Allow" is now, from the moment on when it comes.
  forget one; ask one no; wtype -k Return; until_yes 10 titled one; for _ in {1..16}; do wlrctl pointer click left; sleep 0.16; done; shot "on$on"
  say "clicks that go on in one place agree to nothing$on" not runs one
  sleep 0.8; wlrctl pointer click left; sleep 0.5; say "one click after a pause agrees$on" runs one; no

  # Two questions, one after the other. Whoever goes on after the first has agreed to that one only. With clicks this tests the pause. With Enter it
  # doesn't: the second question comes without the keyboard, so that this has always been right.
  for key in click Return; do
    forget one; forget two; ask one; "$bin/launcher" run "plugin add $shots/two" >/dev/null 2>&1 || true; sleep 1; shot "both$on-$key"
    if [[ $key = click ]]; then for _ in {1..10}; do wlrctl pointer click left; sleep 0.16; done
    else wtype -k Tab -k Return; sleep 0.8; for _ in {1..10}; do wtype -k Return; sleep 0.16; done; fi; shot "second$on-$key"
    say "$key again and again agrees to the first question$on" runs one; say "and not to the second one$on" not runs two; no; no
  done
  "$bin/launcher" hide; await 3 not mapped
}
# All of the launcher has only what is left of the busy processor.
busy() { [[ ${SLOW:-} = no ]] || { taskset -acp "$cpu" $pid >/dev/null; asks ", busy"; }; }
# A no never has to wait, also right after the question has come. Then what is typed is for the prompt again.
at_once() {
  local how
  for how in Escape "Not now"; do
    forget one; ask one no; wlrctl pointer move -9999 -9999; wlrctl pointer move 400 $NOT; wtype -k Return; sleep 0.25
    if [[ $how = Escape ]]; then wtype -k Escape; else wlrctl pointer click left; fi
    rm -f "${shots:?}/started"; sleep 0.1; wtype ze; sleep 0.3; wtype -k Return; say "$how works at once" until_yes 1 test -e "$shots/started"; sleep 0.6
    ! mapped || no
  done
}
ask() { # the plugin, and whether to wait for its question. The mouse is where "Allow" will be.
  mapped || { "$bin/launcher" show; await 3 mapped; sleep 0.3; }
  wlrctl pointer move -9999 -9999; wlrctl pointer move 400 $ALLOW
  wtype "plugin add $shots/$1"; sleep 0.3; [[ -n ${2:-} ]] || { wtype -k Return; reach "$1"; sleep 0.7; }
}
low() {
  forget long; ask long; wlrctl pointer move -9999 -9999; wlrctl pointer move 768 400
  wtype -k Next -k Next -k Next; reach end; wlrctl pointer scroll -30 0; reach switch
}
no() { ! mapped || wtype -k Escape; sleep 0.3; "$bin/launcher" hide; await 3 not mapped; }
forget() { "$bin/launcher" run --wait "plugin remove $1 yes" >/dev/null 2>&1 || true; }
runs() { "$bin/launcher" run --wait "$1" 2>&1 | grep -q 'it runs'; }
# The screen shows this. How it looks is taken from the first time, on a computer that isn't busy. A click that comes sooner would say nothing.
reach() {
  if [[ -e $shots/at-$1.ppm ]]; then until_yes 10 shows "$1" || { echo "  FAIL  the question doesn't come to \"$1\""; shot "missed-$1"; }
  else sleep 1.2; grim -t ppm "$shots/at-$1.ppm"; grim -t ppm -g "$title" "$shots/title-$1.ppm"; fi
}
shows() { alike "$shots/at-$1.ppm"; }
titled() { alike "$shots/title-$1.ppm" -g "$title"; }
# Two pictures of the same can differ in a pixel.
alike() { test "$(grim -t ppm "${@:2}" - | cmp -l - "$1" | head -60 | wc -l)" -lt 60; }

# The same on the empty part of a high row, which is cut off at the upper edge of a long list. If it came into view, one of its buttons would be there.
edge() {
  local gap log="$shots/edge.log"; : > "$log"; "$bin/launcher-ui" --seconds 40 --show --sample "$shots" >> "$log" 2>&1 & pid=$!; await 10 mapped; sleep 0.3
  wtype 'page wide long'; sleep 0.2; wtype -k Return; sleep 0.6
  for gap in 0.08 0.25 0.4; do
    : > "$log"; wlrctl pointer move -9999 -9999; wlrctl pointer move 768 400; wlrctl pointer scroll -999 0; wlrctl pointer scroll 120 0; sleep 0.4; shot edge-$gap-before
    click 1095 250; sleep $gap; wlrctl pointer click left; sleep 0.4; shot edge-$gap
    say "two clicks on a row that is cut off, $gap s apart, are both for the row" test "$(grep -c '^page Row.*None' "$log") $(grep '^page Row' "$log" | sort -u | wc -l)" = "2 1"
  done
  kill $pid; wait $pid 2>/dev/null || true
}
agreed() { until_yes 1 grep -q 'page Submit' "$log"; }

click() { wlrctl pointer move -9999 -9999; wlrctl pointer move "$1" "$2"; sleep 0.1; wlrctl pointer click left; }
mapped() { umbriel layers 2>/dev/null | cut -f2,4 | grep -qx $'launcher\tyes'; }
not() { ! "$@"; }
until_yes() { local i; for ((i = 0; i < $1 * 20; i++)); do "${@:2}" && return; sleep 0.05; done; return 1; }
await() { until_yes "$@" || echo "  FAIL  waited $1 s in vain for: ${*:2}"; } # When it is no point of its own.
say() { local text=$1; shift; if "$@" >/dev/null 2>&1; then echo "  ok    $text"; else echo "  FAIL  $text"; fi; }
shot() { grim "$shots/$1.png"; }

if [[ ${1:-} == inside ]]; then
  # It types, so never on a real screen.
  [[ ${XDG_RUNTIME_DIR:-} == */nested.*/run ]] || { echo "only inside tools/nested" >&2; exit 2; }
  inside; echo "the end"; exit
fi

export root shots; shots=$(realpath -m "${1:-$TMPDIR/ui-clicks}"); mkdir -p "$shots"; : > "$shots/log-real"
printf '[general]\nxwayland = false\nautostart = []\n[output.HEADLESS-1]\nmode = "1920x1080@120"\nscale = 1.25\n' > "$shots/nested.toml"
"$root/tools/nested" -t 480 -c "$shots/nested.toml" -- bash "$self" inside > "$shots/said" 2>&1 || true
grep -E '^  (ok|FAIL|skipped)' "$shots/said" || true
grep -q '^the end$' "$shots/said" || { echo "  FAIL  it stopped before the end: $shots/said"; exit 1; }
echo "screenshots: $shots"
! grep -q FAIL "$shots/said"
