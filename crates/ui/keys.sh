#!/usr/bin/env bash
# Does every key that is typed after `launcher toggle` reach the prompt, and none the program below?
#   crates/ui/keys.sh [rounds]                       after tools/build
# It can't know of the command before the command has run. So keys at the very same moment may lose letters, but only the first ones, which
# the program below then has. From GAP milliseconds on (20) none may be lost. HEAD_START is the same for a launcher that isn't running yet.
set -euo pipefail
self=$(readlink -f "${BASH_SOURCE[0]}") root=$(cd "$(dirname "$self")/../.." && pwd)
: "${TMPDIR:=/tmp}"; export bin=${UI_BIN:-$root/drops/build}

until_yes() { local i; for ((i = 0; i < $1 * 50; i++)); do "${@:2}" && return; sleep 0.02; done; return 1; }
there() { umbriel layers 2>/dev/null | cut -f2,4 | grep -qx "$1"$'\tyes'; }
not() { ! "$@"; }
gone() { not there launcher && not there launcher-keys; }
say() { local text=$1; shift; if "$@" >/dev/null 2>&1; then echo "  ok    $text"; else echo "  FAIL  $text"; fi; }
arrived() { grep -qxF -- "$1-abcdefghijklmnopqrstuvwxyz" "$out/arrived"; }
line() { echo "\$ echo $1-abcdefghijklmnopqrstuvwxyz >> $out/arrived"; }

inside() {
  umbriel msg cheatsheet-close >/dev/null 2>&1 || true
  wtype -s 900000 & # The seat needs a keyboard that stays.
  sleep 0.2; : > "$out/arrived"
  foot -c /dev/null sh -c "cat > $out/below" 2>/dev/null &
  until_yes 10 eval 'umbriel windows | grep -q foot'; sleep 0.5

  # Not running yet: the command starts it. Every line runs in the shell, so what it writes is what was in the prompt.
  "$bin/launcher" toggle & wtype -s "$head_start" -d 3 "$(line first)" -k Return
  say "the very first start, typing $head_start ms after the command" until_yes 12 arrived first
  "$bin/launcher" hide; until_yes 3 gone

  # wtype starts first and waits, so the time it needs to start counts as part of the gap.
  local i lost=0 early=0 middle=0 below all=abcdefghijklmnopqrstuvwxyz; wtype -k Return; sleep 0.1
  for ((i = 1; i <= rounds; i++)); do
    wtype -s "$gap" -d 3 "$(line "$i")" -k Return & "$bin/launcher" toggle
    until_yes 4 arrived "$i" || lost=$((lost + 1))
    "$bin/launcher" hide; until_yes 3 gone || echo "  FAIL  it doesn't hide in round $i"
  done
  sleep 0.1; wtype -k Return; sleep 0.1
  say "$rounds rounds of typing $gap ms after toggle: $lost lost" test "$lost" = 0
  below=$(tail -n +2 "$out/below"); say "and nothing in the program below" test -z "$below"

  for ((i = 1; i <= rounds / 2; i++)); do
    "$bin/launcher" show "\$ >>$out/same echo $i-" & wtype -d 3 $all -k Return
    until_yes 4 grep -q "^$i-" "$out/same" || true
    "$bin/launcher" hide; until_yes 3 gone; sleep 0.05; : > "$out/below"; wtype -k Return; sleep 0.1
    below=$(tr -d '\0\n' < "$out/below")
    [[ -z $below ]] || early=$((early + 1))
    [[ $below$(sed -n "s/^$i-//p" "$out/same") == "$all" ]] || { middle=$((middle + 1)); echo "  round $i: below '$below', prompt '$(grep "^$i-" "$out/same")'"; }
  done
  : > "$out/below"
  say "$((rounds / 2)) rounds at the same moment: the first letters came too early in $early, any other was lost in $middle" test "$middle" = 0

  # Toggles that come too early.
  for ((i = 0; i < 10; i++)); do "$bin/launcher" toggle; sleep "0.0$i"; "$bin/launcher" toggle; done
  say "ten times shown and hidden at once: it is hidden" until_yes 3 gone
  for ((i = 0; i < 9; i++)); do "$bin/launcher" toggle; sleep "0.0$i"; done
  say "nine quick toggles: it is shown" until_yes 3 there launcher
  sleep 0.5; wtype "$(line after)" -k Return
  say "and takes keys" until_yes 3 arrived after
  "$bin/launcher" hide; until_yes 3 gone

  sleep 0.3; wtype -d 2 end -k Return; wtype -M ctrl d -m ctrl; sleep 0.3
  say "nothing else reached the program below" test "$(tr -d '\0\n' < "$out/below")" = end
  "$bin/launcher" quit; sleep 0.5

  # A window that hangs must not keep the keyboard.
  "$bin/launcher-ui" --seconds 60 --show --hang 8 2> "$out/hang" &
  say "a window that will hang is shown" until_yes 8 there launcher
  say "it is gone after a few seconds" until_yes 25 gone
  say "because the program ended itself" grep -q hangs "$out/hang"
}

if [[ ${1:-} == inside ]]; then inside; echo "the end"; exit; fi
export rounds=${1:-50} head_start=${HEAD_START:-300} gap=${GAP:-20} out; out=$(mktemp -d "$TMPDIR/keys.XXXXXX")
printf '[general]\nxwayland = false\nautostart = []\n[output.HEADLESS-1]\nmode = "1920x1080@120"\nscale = 1.25\n' > "$out/nested.toml"
"$root/tools/nested" -t $((120 + rounds * 6)) -o "${OUTPUTS:-1}" -c "$out/nested.toml" -- bash "$self" inside > "$out/said" 2>&1 || true
grep -E '^  (ok|FAIL|the program)' "$out/said" || true
grep -q '^the end$' "$out/said" || { echo "  FAIL  it stopped before the end: $out/said"; exit 1; }
! grep -q FAIL "$out/said"
