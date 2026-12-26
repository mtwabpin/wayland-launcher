#!/usr/bin/env bash
# Does the launcher make room for the windows of others that ask something for it? With real keys in a throwaway compositor. A field for a file asks a
# pretended program for file dialogs on a bus of its own (samples/dialogs.py), and a terminal is the question of a keyring. Says ok or FAIL for each point.
#   crates/ui/dialog.sh [folder for screenshots]      after `tools/build`, about a minute
# UI_BIN: a folder with other programs to test.
set -euo pipefail
self=$(readlink -f "${BASH_SOURCE[0]}") root=$(cd "$(dirname "$self")/../.." && pwd)
: "${TMPDIR:=/tmp}"; export bin=${UI_BIN:-$root/drops/build}; [[ -d $bin/bin ]] && bin=$bin/bin

inside() {
  umbriel msg cheatsheet-close >/dev/null 2>&1 || true
  # The seat needs a keyboard that stays: without one the window loses the focus after every wtype, and hides.
  wtype -s 150000 & sleep 0.2
  swaybg -c '#5a7a6a' >/dev/null 2>&1 & sleep 0.3
  local bus=$XDG_RUNTIME_DIR/bus service; export DBUS_SESSION_BUS_ADDRESS="unix:path=$bus"
  cat > "$bus.conf" <<X
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><listen>unix:path=$bus</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>
X
  dbus-daemon --config-file="$bus.conf" --nofork --nopidfile --nosyslog & await 5 test -S "$bus"
  cd "$shots"; python3 "$root/crates/ui/samples/dialogs.py" > asked 2>&1 & service=$!
  cd "$shots"; await 5 grep -q ready asked

  echo '/tmp/a b.png' > mode; field; shot before
  say "a page opens no dialog by itself" not grep -q '^asked' asked
  wtype -k Return; say "Enter in a field for a file does, and the launcher hides" until_yes 2 not mapped; sleep 0.3
  say "it asks once, and without a parent" test "$(grep '^asked' asked)" = "asked for 'Choose a file' with the parent ''"
  say "it comes back with the answer" until_yes 4 mapped; sleep 0.6; shot chosen
  say "the page gets the path" told '"/tmp/a b.png"'

  # Its provider forgets this page when the window hides. For the dialog it doesn't hear of that, but for the user it does.
  field once; wtype -k Return; await 2 not mapped; await 4 mapped; sleep 0.6
  say "the path also gets to a page that ends when the window hides" told '"/tmp/a b.png"'; say "which hears nothing of the dialog" not grep -qx closed log
  touch files/toggle; await 3 not mapped; sleep 0.3; say "but it does when the user hides the window" test "$(grep -cx closed log)" = 1
  echo never > mode; field once; wtype -k Return; await 2 not mapped; touch files/toggle; await 3 mapped; sleep 0.4; touch files/toggle; await 3 not mapped; sleep 0.3
  say "also with a dialog that never ends" test "$(grep -cx closed log)" = 1

  echo cancel > mode; field; wtype -k Return; await 2 not mapped
  say "it comes back after a cancel" until_yes 4 mapped; sleep 0.4; say "with nothing for the page" not told
  wtype /tmp/typed; sleep 0.6; say "and the path can be typed" told '"/tmp/typed"'

  echo never > mode; field; wtype -k Return; await 2 not mapped; sleep 1
  say "without an answer it stays hidden" not mapped
  touch files/toggle; say "its key shows it" until_yes 3 mapped; sleep 0.5; shot never
  wtype /tmp/typed; sleep 0.6; say "the page is still there" told '"/tmp/typed"'

  echo late > mode; field; wtype -k Return; await 2 not mapped; touch files/toggle; await 3 mapped; sleep 0.4
  wtype -k Escape; sleep 0.3; say "the page is closed meanwhile" grep -q '^page Closed' log
  wtype fi; sleep 0.2; touch now; await 3 answered 4; sleep 0.7; shot late
  say "then a late answer goes nowhere" not grep -q 'late.png' log; say "and nothing breaks" kill -0 "$pid"

  kill $service; wait $service 2>/dev/null || true
  field; wtype -k Return; sleep 1.5; shot none; say "without such a program it stays" mapped
  say "and says why on its error output" grep -q 'no dialog for files' log
  wtype /tmp/typed; sleep 0.6; say "and the path can be typed too" told '"/tmp/typed"'
  keyring
}

# A keyring asks for its password in a window of its own. Nobody could type into that while the launcher has the keyboard.
keyring() {
  printf '#!/bin/sh\nexec foot -c /dev/null -a question sh -c %s\n' "'read -r said; echo \"\$said\" > \"$shots/said-to-it\"; test \"\$said\" = yes'" > files/ask; chmod +x files/ask
  begin; question
  say "a keyring asks" until_yes 4 asks; say "and the launcher has nothing on the screen by then" not covers; sleep 0.8; shot question
  say "and doesn't come back by itself" not mapped
  wtype yes -k Return; say "what is typed goes to the question" until_yes 3 grep -qx yes said-to-it
  say "after a yes the launcher is back" until_yes 4 mapped; sleep 0.6; shot answered
  wtype x; say "and its page has the keyboard" until_yes 2 grep -q '^page Change' log
  begin; question; await 4 asks; sleep 0.8; wtype no -k Return; await 3 grep -qx no said-to-it; await 3 grep -q '^the keyring says Err' log; sleep 0.7
  say "after a no it stays away" not mapped; touch files/toggle; say "until its key shows it" until_yes 3 mapped
  # The user looks something up meanwhile, and gives the keyboard back.
  begin; question; await 4 asks; touch files/toggle; await 3 mapped; sleep 0.4; touch files/toggle; await 3 not mapped; sleep 0.5
  wtype yes -k Return; say "it can also be shown and hidden again while the keyring asks" until_yes 3 grep -qx yes said-to-it
}
question() { rm -f "${shots:?}/said-to-it"; wtype '$ keyring' -k Return; }
asks() { umbriel windows 2>/dev/null | grep -q question; }
covers() { umbriel layers 2>/dev/null | cut -f2,4 | grep -qxE $'launcher(-keys)?\tyes'; } # The window, or the surface that takes the keyboard early.

# A fresh program.
begin() {
  if [[ -n ${pid:-} ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
  "$bin/launcher-ui" --seconds 40 --show --sample "$shots/files" > log 2>&1 & pid=$!; await 10 mapped; sleep 0.5
}
# With a page, and the keyboard in its field for a file.
field() {
  begin; wtype "page ${1:-form}"; sleep 0.2; wtype -k Return; sleep 0.8
  local i; for i in {1..7}; do wtype -k Tab; done; sleep 0.3
}
told() { grep -q "^page Change .*\"photo\".*${1:-}" log; }
answered() { [[ $(grep -c '^answered' asked) = "$1" ]]; }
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

export root shots; shots=$(realpath -m "${1:-$TMPDIR/ui-dialog}"); mkdir -p "$shots/files"
rm -f "${shots:?}/now" "${shots:?}/asked" "${shots:?}/files/toggle"
printf '[general]\nxwayland = false\nautostart = []\n[output.HEADLESS-1]\nmode = "1920x1080@120"\nscale = 1.25\n' > "$shots/nested.toml"
"$root/tools/nested" -t 140 -c "$shots/nested.toml" -- bash "$self" inside > "$shots/said" 2>&1 || true
grep -E '^  (ok|FAIL)' "$shots/said" || true
grep -q '^the end$' "$shots/said" || { echo "  FAIL  it stopped before the end: $shots/said"; exit 1; }
echo "screenshots: $shots"
! grep -q FAIL "$shots/said"
