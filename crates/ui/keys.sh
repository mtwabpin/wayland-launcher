#!/usr/bin/env bash
# Does every key that is typed after `launcher toggle` reach the prompt, and none the program below?
#   crates/ui/keys.sh [rounds]                       after tools/build
# It can't know of the command before the command has run. So the rule has no clock in it: what is typed after the command has returned is never lost, and
# of what is typed earlier only the first letters may be missing, which the program below then has.
# GAPS="0 10 20 40": only counts, in ROUNDS rounds for each number, how often a letter so many milliseconds after a real launcher key (Super+D)
# goes to the program below. That is the time the compositor needs to start the command.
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

  if [[ -n $GAPS ]]; then gaps; return; fi

  # Not running yet: the command starts it. Every line runs in the shell, so what it writes is what was in the prompt.
  "$bin/launcher" toggle; wtype -d 3 "$(line first)" -k Return
  say "the very first start: what is typed after the command arrives" until_yes 12 arrived first
  "$bin/launcher" hide; until_yes 3 gone; sleep 0.2

  local mode i all=abcdefghijklmnopqrstuvwxyz below whole early wrong typing
  for mode in after during; do
    whole=0 early=0 wrong=0
    for ((i = 1; i <= rounds; i++)); do
      : > "$out/below"; : > "$out/same"
      [[ $mode == after ]] || { wtype -d 2 $all -k Return & typing=$!; }
      "$bin/launcher" show "\$ >>$out/same echo $i-"
      if [[ $mode == after ]]; then wtype -d 2 $all -k Return; else wait "$typing"; fi
      until_yes 4 grep -q "^$i-" "$out/same" || true
      "$bin/launcher" hide; until_yes 3 gone || echo "  FAIL  it doesn't hide in round $i"
      sleep 0.05; wtype -k Return; sleep 0.1; below=$(tr -d '\0\n' < "$out/below")
      if [[ $below$(sed -n "s/^$i-//p" "$out/same") != "$all" ]]; then
        wrong=$((wrong + 1)); echo "  round $i, $mode: below '$below', prompt '$(cat "$out/same")'"
      elif [[ -n $below ]]; then early=$((early + 1)); else whole=$((whole + 1)); fi
    done
    if [[ $mode == after ]]; then say "typed after the command: $whole of $rounds rounds arrive whole" test "$whole" = "$rounds"
    else say "typed while it runs: $whole of $rounds whole, the first letters too early in $early, others lost in $wrong" test "$wrong" = 0; fi
  done
  : > "$out/below"

  whole=0
  for ((i = 1; i <= rounds; i++)); do
    "$bin/launcher" toggle; wtype -d 2 "$(line "toggle$i")" -k Return
    if until_yes 4 arrived "toggle$i"; then whole=$((whole + 1)); fi
    "$bin/launcher" toggle; until_yes 3 gone
  done
  say "toggle too: $whole of $rounds rounds arrive whole" test "$whole" = "$rounds"
  : > "$out/below"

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

  held

  # A window that hangs must not keep the keyboard.
  "$bin/launcher-ui" --seconds 60 --show --hang 8 2> "$out/hang" &
  say "a window that will hang is shown" until_yes 8 there launcher
  say "it is gone after a few seconds" until_yes 25 gone
  say "because the program ended itself" grep -q hangs "$out/hang"
}

# The launcher key is Super+D here, and Super with any other letter leaves a file: a letter that the compositor took.
taken() { [[ -n $(ls "$out/taken") ]]; }
fresh() { "$bin/launcher" hide; until_yes 3 gone; sleep 0.2; rm -f "$out"/taken/*; }
held() {
  "$bin/launcher-ui" --seconds $((90 + rounds * 5)) 2>/dev/null & local pid=$! i from got lost whole=0 early=0 wrong=0 all=abcefghijklmn
  sleep 2; "$bin/launcher" show; until_yes 8 there launcher
  # Letters with Super still down. As above, only the first ones may come too early. The compositor gets its shortcuts back 0.6 s after the launcher has
  # the keyboard, so a round that took longer says nothing. The line for the shell is added once Super is up.
  for ((i = 0; i < rounds; i++)); do
    fresh; : > "$out/same"; from=${EPOCHREALTIME/./}
    wtype -M logo -k d -s 200 -d 2 $all -m logo; from=$((${EPOCHREALTIME/./} - from))
    if ((from > 600000)); then echo "  round $i with Super: too slow to say anything"; continue; fi
    until_yes 3 there launcher; sleep 0.3; wtype -k Home '$ echo ' -k End " >> $out/same" -k Return
    until_yes 2 test -s "$out/same" || true; sleep 0.1
    got=$(cat "$out/same"); lost=$(cd "$out/taken"; printf %s *); [[ $lost != '*' ]] || lost=
    if [[ $got == "$all" && -z $lost ]]; then whole=$((whole + 1)); elif [[ $lost$got == "$all" ]]; then early=$((early + 1))
    else wrong=$((wrong + 1)); echo "  round $i with Super: the compositor took '$lost', prompt '$got'"; fi
  done
  say "typed with Super still down: $whole whole, the first letters too early in $early, others lost in $wrong" test "$wrong" = 0
  fresh; wtype -M logo -k d -s 900 -k d -m logo
  say "a moment later the launcher key closes it, with Super still down" until_yes 3 gone
  fresh; wtype -M logo -k d -m logo -s 300 -M logo -k d -m logo
  say "and at once when Super was up in between" until_yes 3 gone
  fresh; wtype -M logo -k d -s 1500 -k g -m logo
  say "with Super held down the compositor gets its shortcuts back" until_yes 1 taken
  fresh; wtype -M logo -k d -s 560 -k f -m logo & until_yes 1 there launcher || true; kill -9 $pid; wait $!
  say "at once when the launcher ends" until_yes 1 taken
  "$bin/launcher-ui" --seconds 60 --hang 3 2> "$out/hidden" & pid=$!; sleep 6; rm -f "$out"/taken/*
  wtype -M logo -k d -s 1500 -k f -m logo
  say "and also when it hangs" until_yes 1 taken
  say "which leaves nothing on the screen" until_yes 17 gone
  say "and the program ends, so that the next start is a fresh one" until_yes 17 ended $pid
  LAUNCHER_HANG=1 "$bin/launcher-ui" --seconds 60 2>/dev/null & pid=$!; sleep 4; rm -f "$out"/taken/*
  wtype -M logo -k d -s 1500 -k f -m logo
  say "the same when it hangs with its window open" until_yes 1 taken
  say "that program ends too" until_yes 17 ended $pid
  # Hidden again before anybody noticed that it hangs.
  "$bin/launcher-ui" --seconds 60 --hang 3 2>/dev/null & pid=$!; sleep 6; "$bin/launcher" show; "$bin/launcher" hide
  say "and one that was hidden at once" until_yes 17 ended $pid
  "$bin/launcher-ui" --seconds 60 --hang 3 2>/dev/null & pid=$!; sleep 6; "$bin/launcher" quit 2>/dev/null || true
  say "quit ends one that hangs" until_yes 12 ended $pid
}
ended() { ! kill -0 "$1"; }

gaps() {
  "$bin/launcher-ui" --seconds 600 2>/dev/null & sleep 2; "$bin/launcher" show; until_yes 5 there launcher; fresh
  local gap i early
  for gap in $GAPS; do
    early=0
    for ((i = 1; i <= rounds; i++)); do
      wtype -k Return; sleep 0.05; : > "$out/below"
      wtype -M logo -k d -m logo $( ((gap)) && echo "-s $gap") -k x -k y -k z; until_yes 3 there launcher; sleep 0.2; fresh; wtype -k Return; sleep 0.1
      [[ -z $(tr -d '\0\n' < "$out/below") ]] || early=$((early + 1))
    done
    echo "  ok    $gap ms after the key: a letter went to the program below in $early of $rounds rounds"
  done
}

if [[ ${1:-} == inside ]]; then
  # It types and clicks, so never on a real screen.
  [[ ${XDG_RUNTIME_DIR:-} == */nested.*/run ]] || { echo "only inside tools/nested" >&2; exit 2; }
  inside; echo "the end"; exit
fi
export rounds=${1:-50} GAPS=${GAPS:-} out; out=$(mktemp -d "$TMPDIR/keys.XXXXXX"); mkdir "$out/taken"
printf '[general]\nxwayland = false\nautostart = []\n[output.HEADLESS-1]\nmode = "1920x1080@120"\nscale = 1.25\n[keybinds]\n' > "$out/nested.toml"
echo "\"Mod+D\" = { action = \"spawn $bin/launcher toggle\", repeat = false }" >> "$out/nested.toml"
for key in {A..C} {E..Z}; do echo "\"Mod+$key\" = { action = \"spawn touch $out/taken/${key,}\", repeat = false }"; done >> "$out/nested.toml"
"$root/tools/nested" -t $((320 + rounds * 22)) -o "${OUTPUTS:-1}" -c "$out/nested.toml" -- bash "$self" inside > "$out/said" 2>&1 || true
grep -E '^  (ok|FAIL|round)' "$out/said" || true
grep -q '^the end$' "$out/said" || { echo "  FAIL  it stopped before the end: $out/said"; exit 1; }
! grep -q FAIL "$out/said"
