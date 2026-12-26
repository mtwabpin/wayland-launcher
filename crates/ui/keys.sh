#!/usr/bin/env bash
# Does every key that is typed after `launcher toggle` reach the prompt, and none the program below?
#   crates/ui/keys.sh [rounds]                       after tools/build
# It can't know of the command before the command has run. So the rule has no clock in it: what is typed after the command has returned is never lost, and
# of what is typed earlier only the first letters may be missing, which the program below then has.
# GAPS="0 10 20 40": only counts, in ROUNDS rounds for each number, how often a letter so many milliseconds after a real launcher key (Super+D)
# goes to the program below. That is the time the compositor needs to start the command.
# ONLY=replaced, held, texts, unseen or between: just this part.
set -euo pipefail
self=$(readlink -f "${BASH_SOURCE[0]}") root=$(cd "$(dirname "$self")/../.." && pwd)
: "${TMPDIR:=/tmp}"; export bin=${UI_BIN:-$root/drops/build}; [[ -d $bin/bin ]] && bin=$bin/bin

until_yes() { local i; for ((i = 0; i < $1 * 50; i++)); do "${@:2}" && return; sleep 0.02; done; return 1; }
there() { umbriel layers 2>/dev/null | cut -f2,4 | grep -qx "$1"$'\tyes'; }
not() { ! "$@"; }
gone() { not there launcher && not there launcher-keys; }
say() { local text=$1; shift; if "$@" >/dev/null 2>&1; then echo "  ok    $text"; else echo "  FAIL  $text"; fi; }
arrived() { grep -qxF -- "$1-abcdefghijklmnopqrstuvwxyz" "$out/arrived"; }
# The word shows that the program below is still there and listens. Without it, an empty file would say nothing.
untouched() { wtype -d 2 end -k Return; until_yes 5 grep -qa 'end$' "$out/below"; [[ $(tr -d '\0\n' < "$out/below") == end ]]; }
line() { echo "\$ echo $1-abcdefghijklmnopqrstuvwxyz >> $out/arrived"; }

inside() {
  umbriel msg cheatsheet-close >/dev/null 2>&1 || true
  wtype -s 1800000 & # The seat needs a keyboard that stays.
  sleep 0.2; : > "$out/arrived"
  foot -c /dev/null sh -c "cat > $out/below" 2>/dev/null &
  until_yes 10 eval 'umbriel windows | grep -q foot'; sleep 0.5

  if [[ -n $GAPS ]]; then gaps; return; fi
  if [[ -n $ONLY ]]; then "$ONLY"; return; fi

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

  sleep 0.3; say "nothing else reached the program below" untouched
  "$bin/launcher" quit; sleep 0.5

  held
  replaced
  texts
  unseen
  between

  if ! made_for_tests hang; then
    echo "  skipped  a launcher that hangs: only a development build can be told to"
    return
  fi
  # The same with its window on the screen.
  "$bin/launcher-ui" --seconds 60 --show --hang 8 2> "$out/hang" &
  say "a window that will hang is shown" until_yes 8 there launcher
  say "it is gone after a few seconds" until_yes 25 gone
  say "because the program ended itself" grep -q hangs "$out/hang"
}

# The launcher key is Super+D here, and Super+F leaves a file. Letters typed while Super is still down go to the compositor's shortcuts, as with any
# program: docs/DECISIONS.md says why.
fresh() { "$bin/launcher" hide; until_yes 3 gone; sleep 0.2; }
held() {
  "$bin/launcher-ui" --seconds 60 2>/dev/null & local pid=$!
  sleep 2; "$bin/launcher" show; until_yes 8 there launcher || true
  wtype -M logo -k f -m logo
  say "with Super down the compositor's own shortcuts work" until_yes 3 test -e "$out/taken"
  fresh; wtype -M logo -k d -s 900 -k d -m logo
  say "the launcher key pressed again closes it, with Super still down" until_yes 3 gone
  fresh; wtype -M logo -k d -m logo -s 300 -M logo -k d -m logo
  say "and with Super up in between" until_yes 3 gone
  "$bin/launcher" quit; until_yes 10 ended $pid || true
  made_for_tests hang || return 0

  # A window that hangs must not keep the keyboard, nor keep the next launcher from starting.
  "$bin/launcher-ui" --seconds 60 --hang 3 2>/dev/null & pid=$!; sleep 6; wtype -M logo -k d -m logo; sleep 0.5
  say "a launcher that hangs is asked to show itself, and leaves nothing on the screen" until_yes 17 gone
  say "it ends, so that the next start is a fresh one" until_yes 17 ended $pid
  # Hidden again before anybody noticed that it hangs.
  "$bin/launcher-ui" --seconds 60 --hang 3 2>/dev/null & pid=$!; sleep 6; "$bin/launcher" show; "$bin/launcher" hide
  say "also when it was hidden at once" until_yes 17 ended $pid
  "$bin/launcher-ui" --seconds 60 --hang 3 2>/dev/null & pid=$!; sleep 6; "$bin/launcher" quit 2>/dev/null || true
  say "quit ends one that hangs" until_yes 12 ended $pid
}
# Hidden and shown again when the first window is just about to take the keyboard over. It is out of date then, and must not let go of the keyboard for
# the next one, which isn't there yet. Each window waits at that point here, so that this happens every time, and the keys are typed all through it.
replaced() {
  local i whole=0 stopped=0 before
  made_for_tests slow || { echo "  skipped  a window that is replaced while it opens: only a development build can be slow on purpose"; return 0; }
  LAUNCHER_TRACE=keys "$bin/launcher-ui" --seconds 120 --slow 600 2> "$out/replaced" & local pid=$!; sleep 3; : > "$out/below"
  for i in 1 2 3 4 5; do
    before=$(held_back); "$bin/launcher" toggle; if until_yes 5 eval '(($(held_back) > before))'; then stopped=$((stopped + 1)); fi
    "$bin/launcher" toggle; "$bin/launcher" toggle
    wtype -d 20 "$(line "replaced$i")" -k Return
    if until_yes 8 arrived "replaced$i"; then whole=$((whole + 1)); fi
    "$bin/launcher" hide; until_yes 3 gone; sleep 0.5
  done
  say "each window was stopped just before it takes the keyboard over: $stopped of 5" test $stopped = 5
  say "a window that is replaced while it opens: $whole of 5 lines arrive whole" test $whole = 5
  say "and nothing goes to the program below" untouched
  "$bin/launcher" quit; until_yes 10 ended $pid || true
}
held_back() { grep -c "held back" "$out/${1:-replaced}" || true; }
# `launcher show <text>`: what is typed before it belongs to the time before it, what is typed after it comes behind the text, and an Enter counts for a text
# only when somebody can have read it or has typed something after it. The window is slow here, or busy with F12 as in `between`, so that all of it happens in
# one moment: before the window is on the screen, or just when it has got the keyboard and doesn't know that yet. In the second case what is typed after the
# text may come before it, but an Enter never starts a text that nobody has read.
texts() {
  local i shell=0 later=0 app=0 alone=0 fast=0 busy=0 own=0 page=0 late=0 lateapp=0 n=${TEXTS:-3} foreign="\$ >>$out/foreign echo foreign"
  made_for_tests slow || { echo "  skipped  a text that comes while the window opens: only a development build can be slow on purpose"; return 0; }
  mkdir -p "$XDG_DATA_HOME/applications"; export XDG_DATA_DIRS="$out/none"
  printf '[Desktop Entry]\nType=Application\nName=Zebra test\nExec=touch %s/started\n' "$out" > "$XDG_DATA_HOME/applications/zebra.desktop"
  : > "$out/foreign"; : > "$out/below"
  LAUNCHER_TRACE=yes "$bin/launcher-ui" --seconds 420 --slow 1500 2> "$out/texts" & local pid=$!; sleep 3
  show() { "$bin/launcher" show "$@"; }
  stops() { local before what=$1; before=$(count "$what" texts); show; until_yes 8 eval '(($(count "$what" texts) > before))' || echo "  FAIL  no window that is $what"; }
  opens() { stops "still opening"; }
  open() { local before; before=$(count settled texts); show "$@"; until_yes 8 eval '(($(count settled texts) > before))' || echo "  FAIL  no window"; sleep 0.3; }
  hold() { local before; before=$(count "held back" texts); wtype -k F12; until_yes 6 eval '(($(count "held back" texts) > before))' || echo "  FAIL  the window isn't busy"; }
  # Twice: between the end of what catches the keys and a slow window that still comes, nothing is there for a moment.
  closes() { "$bin/launcher" hide; until_yes 5 gone; sleep 0.3; until_yes 5 gone; sleep 0.2; }
  started() { until_yes 8 test -e "$out/started" && rm -f "${out:?}/started"; }
  runs() { wtype -k Return; until_yes 4 grep -q "foreign$1" "$out/foreign"; } # The text is there, and now somebody can have read it.
  none() { ! grep -q "foreign$1" "$out/foreign"; }

  for ((i = 1; i <= n; i++)); do
    opens; wtype -d 5 ls; show "\$ >>$out/arrived echo text$i-"; wtype -d 5 abcdefghijklmnopqrstuvwxyz -k Return
    if until_yes 8 arrived "text$i"; then shell=$((shell + 1)); fi; closes
    opens; wtype -d 5 "$(line "own$i")" -k Return; show "${foreign}A$i"; sleep 4
    if arrived "own$i" && none "A$i" && runs "A$i"; then own=$((own + 1)); fi; closes
    opens; wtype -d 5 zebra -k Return; show "${foreign}B$i"; if started && sleep 1 && none "B$i"; then app=$((app + 1)); fi; closes
    stops "held back"; wtype -d 5 "$(line "late$i")" -k Return; show "${foreign}G$i"; sleep 2
    if arrived "late$i" && none "G$i" && runs "G$i"; then late=$((late + 1)); fi; closes
    stops "held back"; wtype -d 5 zebra -k Return; show "${foreign}H$i"; if started && sleep 1 && none "H$i"; then lateapp=$((lateapp + 1)); fi; closes
    show "${foreign}C$i"; wtype -k Return; sleep 4.5; if none "C$i" && runs "C$i"; then alone=$((alone + 1)); fi; closes
    show zebr; wtype a -k Return; if started; then fast=$((fast + 1)); fi; closes
    open; hold; wtype -d 5 "$(line "busy$i")" -k Return; show "${foreign}D$i"; sleep 2; hold; wtype -k BackSpace; show "${foreign}E$i"; sleep 2
    if arrived "busy$i" && none "[DE]$i" && runs "E$i"; then busy=$((busy + 1)); fi; closes
    open; hold; wtype -d 5 zebra -k Return; show "${foreign}F$i"; if started && sleep 1 && none "F$i"; then later=$((later + 1)); fi; closes
    # A page that is there when the window opens, with the keyboard.
    open; wtype -d 5 wallpaper; sleep 0.5; wtype -k Return; sleep 1.2; grim "$out/page$i.png"; closes
    opens; wtype -d 5 ls -k Return; show "\$ >>$out/arrived echo page$i-"; wtype -d 5 abcdefghijklmnopqrstuvwxyz -k Return
    if until_yes 8 arrived "page$i"; then page=$((page + 1)); fi; sleep 0.3; closes
  done
  say "while the window opens: a text takes the place of the letters from before it, and gets those from after it: $shell of $n" test $shell = $n
  say "a line with its Enter from before the text runs, and the text only when somebody presses Enter for it: $own of $n" test $own = $n
  say "an Enter that waits for results starts what it was for, and not the text: $app of $n" test $app = $n
  say "the same just when the window has got the keyboard: the line runs in $late of $n, the app starts in $lateapp of $n" test $late$lateapp = $n$n
  say "Enter alone, before anybody can have read the text, does nothing, and nor does it later: $alone of $n" test $alone = $n
  say "a letter and Enter right after the command work, however quick: $fast of $n" test $fast = $n
  say "in an open window that is busy, a line with its Enter from before the text runs, and the text doesn't: $busy of $n" test $busy = $n
  say "there too an Enter that waits is for what was typed: $later of $n" test $later = $n
  say "with a page open, what is typed after the text comes behind it: $page of $n" test $page = $n

  # Mod+T gives the open window such a text, and Enter comes just after it.
  open; for i in 1 2 3 4 5; do
    ((i == 1)) || wtype -k Escape # Or this Enter could be for the text of the round before.
    sleep 0.3; wtype -M logo -k t -m logo -s 120 -k Return; sleep 0.8
  done
  say "in an open window, an Enter that was meant for something else doesn't count for a new text" none T
  say "but does once somebody can have read it" runs T; closes
  say "and nothing of this goes to the program below" untouched
  "$bin/launcher" quit; until_yes 10 ended $pid || true
}
count() { grep -c "$1" "$out/$2" || true; }
# The first command starts the launcher and shows it, and the next one hides it before there was any window. Then nothing has loaded the graphics yet, and
# the first window that somebody sees would take as long as at the very first start.
unseen() {
  made_for_tests slow || { echo "  skipped  hidden before the first window: only a development build can be slow on purpose"; return 0; }
  LAUNCHER_TRACE=yes "$bin/launcher-ui" --seconds 40 --show --slow 1500 2> "$out/unseen" & local pid=$!
  until_yes 10 grep -q "held back before the first window" "$out/unseen" || true; "$bin/launcher" hide
  say "hidden before the first window opens: the graphics are loaded all the same" until_yes 15 grep -q ' warm$' "$out/unseen"
  say "and no window was shown for that" not grep -q ' opening ' "$out/unseen"
  "$bin/launcher" show; until_yes 8 grep -q ' settled 3$' "$out/unseen" || true; "$bin/launcher" hide; until_yes 3 gone
  "$bin/launcher" quit; until_yes 10 ended $pid || true
  LAUNCHER_TRACE=yes "$bin/launcher-ui" --seconds 20 --show 2> "$out/seen" & pid=$!; until_yes 10 grep -q ' settled 1$' "$out/seen" || true
  "$bin/launcher" hide; until_yes 3 gone; sleep 0.5
  say "a start that shows its window loads them only once" not grep -q 'warming up' "$out/seen"
  "$bin/launcher" quit; until_yes 10 ended $pid || true
}
# A window that has the keyboard is busy for a moment, and is hidden and shown again meanwhile. It doesn't know that yet, so what is typed between the two
# commands still goes to it. It belongs to the next one, before what is typed after them. F12 keeps the window busy here.
between() {
  local i whole=0 busy=0 before
  made_for_tests slow || { echo "  skipped  a busy window that is replaced: only a development build can be slow on purpose"; return 0; }
  LAUNCHER_TRACE=keys "$bin/launcher-ui" --seconds 160 --slow 1500 2> "$out/between" & local pid=$!; sleep 3; : > "$out/below"
  for i in 1 2 3 4 5; do
    before=$(grep -c settled "$out/between" || true); "$bin/launcher" show; until_yes 8 eval '(($(grep -c settled "$out/between") > before))' || true; sleep 0.2
    before=$(held_back between); wtype -k F12; if until_yes 5 eval '(($(held_back between) > before))'; then busy=$((busy + 1)); fi
    "$bin/launcher" hide; wtype -d 5 "\$ echo between$i-abcdefg"; "$bin/launcher" show; wtype -d 5 "hijklmnopqrstuvwxyz >>$out/arrived" -k Return
    if until_yes 8 arrived "between$i"; then whole=$((whole + 1)); fi
    "$bin/launcher" hide; until_yes 5 gone; sleep 0.3
  done
  say "each window was busy when it was hidden: $busy of 5" test $busy = 5
  say "what is typed between hiding and showing it goes to the next window, and in its order: $whole of 5" test $whole = 5
  say "and nothing goes to the program below" untouched
  "$bin/launcher" quit; until_yes 10 ended $pid || true
}
# Does it know this option? A package doesn't, nor does a version from before the option. It ends at once then, the next command starts one without it,
# and everything would seem to work.
made_for_tests() { ("$bin/launcher-ui" "--$1" 2>&1 || true) | grep -q 'needs a value'; }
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
export rounds=${1:-50} GAPS=${GAPS:-} ONLY=${ONLY:-} out; out=$(mktemp -d "$TMPDIR/keys.XXXXXX")
printf '[general]\nxwayland = false\nautostart = []\n[output.HEADLESS-1]\nmode = "1920x1080@120"\nscale = 1.25\n[keybinds]\n' > "$out/nested.toml"
echo "\"Mod+D\" = { action = \"spawn $bin/launcher toggle\", repeat = false }" >> "$out/nested.toml"
echo "\"Mod+T\" = { action = \"spawn $out/new-text\", repeat = false }" >> "$out/nested.toml"
printf '#!/bin/sh\nexec "%s" show "$ >>%s/foreign echo foreignT"\n' "$bin/launcher" "$out" > "$out/new-text"; chmod +x "$out/new-text"
echo "\"Mod+F\" = { action = \"spawn touch $out/taken\", repeat = false }" >> "$out/nested.toml"
"$root/tools/nested" -t $((700 + rounds * 16)) -o "${OUTPUTS:-1}" -c "$out/nested.toml" -- bash "$self" inside > "$out/said" 2>&1 || true
grep -E '^  (ok|FAIL|round|skipped)' "$out/said" || true
grep -q '^the end$' "$out/said" || { echo "  FAIL  it stopped before the end: $out/said"; exit 1; }
! grep -q FAIL "$out/said"
