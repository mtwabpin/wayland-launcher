#!/usr/bin/env bash
# Does every key that is typed after `launcher toggle` reach the prompt, and none the program below?
#   crates/ui/keys.sh [rounds]                       after tools/build
# It can't know of the command before the command has run. So the rule has no clock in it: what is typed after the command has returned is never lost, and
# of what is typed earlier only the first letters may be missing, which the program below then has.
# GAPS="0 10 20 40": only counts, in ROUNDS rounds for each number, how often a letter so many milliseconds after a real launcher key (Super+D)
# goes to the program below. That is the time the compositor needs to start the command.
# ONLY=replaced, held, texts, unseen, between, presses, cells or folded: just this part.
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
  "$root/tools/look-10" "$bin"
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
  if made_for_tests sample; then presses; cells; else echo "  skipped  held keys on a page, and pages made of characters: only a development build has made-up pages"; fi
  folded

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
  rm -f "$XDG_STATE_HOME/launcher/unanswered" # The parts after this one want a start as always, see `folded`.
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
# Characters that are blocks fill their cells and nothing else: 20 by 10 of them are one rectangle in one color, without gaps.
cells() {
  local said=$out/cells pid= color size part
  mkdir -p "$out/files"; sample; page blocks; grim -t ppm "$out/blocks.ppm"
  color=$(magick "$out/blocks.ppm" -format '%[hex:p{960,560}]' info:)
  # All that isn't this color goes black, and then the black edge around it.
  size=$(magick "$out/blocks.ppm" -fill black +opaque "#$color" -fill white -opaque "#$color" -trim +repage -format '%w %h %[fx:mean]' info:)
  read -r -a part <<< "$size"
  say "blocks are one rectangle, 20 by 10 cells: ${part[0]} x ${part[1]} pixels, filled ${part[2]}" \
    test "$((part[0] % 20)) $((part[1] % 10)) ${part[2]} $((part[0] > 200))" = "0 0 1 1"
  # A line that is read from the right lies between two of blocks. If it hung out at a side, the blocks wouldn't fill the whole width.
  sample; page 'from the right'; grim -t ppm "$out/right.ppm"; color=$(magick "$out/right.ppm" -format '%[hex:p{960,240}]' info:)
  read -r -a part <<< "$(magick "$out/right.ppm" -crop 1040x165+440+236 +repage -fill black -opaque "#$color" -fill white +opaque black \
    -trim +repage -crop '1x3@' +repage -format '%[fx:mean] ' info:)"
  say "a line read from the right lies inside its grid: ${part[*]}" test "${part[0]} ${part[2]}" = "1 1" -a "${part[1]}" != 0
  # Many characters that haven't been there yet come with several pictures, also when the page stays as it is. Here are 50 columns and 40 rows of 12 pixels.
  sample; page different; sleep 2; grim -t ppm "$out/different.ppm"
  size=$(magick "$out/different.ppm" -crop 600x480+660+245 +repage -colorspace gray -threshold 25% -scale '50x40!' -threshold 0 -format '%[fx:mean*2000]' info:)
  say "different characters are all there: $size of 2000" test "$size" = 2000
  kill "$pid"; wait "$pid" || true
}
# A window with the made-up pages of sample/pages.rs, and one of these. Whoever calls them has `said`, where it writes to, and `pid`.
sample() {
  [[ -z $pid ]] || { kill "$pid"; wait "$pid" || true; } 2>/dev/null
  "$bin/launcher-ui" --seconds 90 --show --sample "$out/files" "$@" > "$said" 2>&1 & pid=$!
  until_yes 15 there launcher; sleep 0.5
}
page() { wtype "page $1"; sleep 0.2; wtype -k Return; sleep 0.7; }
# A key that is held down presses once, however a layout makes the sign and whatever else happens meanwhile: rather one press too few than one too many. The
# keys come from samples/keyboard.py, which has real layouts, and the pages are the made-up ones of sample/pages.rs.
presses() {
  local remove='Row { card: "tasks", row: "call", button: Some("remove") }' said=$out/presses pid= allow='page Submit' change='page Change' again got before
  mkdir -p "$out/files"; export XCOMPOSEFILE=$out/compose LC_CTYPE=en_US.UTF-8
  printf 'include "%%L"\n<Multi_key> <a> <space> : "two signs"\n<Multi_key> <b> <Return> : "x"\n' > "$XCOMPOSEFILE"
  type() { python3 -I "$root/crates/ui/samples/keyboard.py" "$@"; }
  heard() { grep -cF -- "$1" "$said" || true; }
  toggle() { touch "$out/files/toggle"; until_yes 5 "$@"; }
  repeat() { local i; for ((i = 0; i < $1; i++)); do echo "${@:2}"; done; }
  # gives NUMBER TEXT WHAT LAYOUT KEYS...: how often the page hears WHAT when these keys are typed.
  gives() {
    before=$(heard "$3"); type "${@:4}"; sleep 0.3; got=$(($(heard "$3") - before))
    say "$2: $got of $1" test "$got" = "$1"
  }

  sample; page todo; wtype -k Down -k Down -k Right; sleep 0.2
  gives 20 "twenty quick spaces" "$remove" us $(repeat 20 SPCE)
  gives 20 "twenty quick Enters" "$remove" us $(repeat 20 RTRN)
  gives 1 "a space held down" "$remove" us +SPCE 1000 -SPCE
  gives 1 "Enter held down" "$remove" us +RTRN 1000 -RTRN
  gives 1 "the Enter of the number pad held down" "$remove" us +KPEN 1000 -KPEN
  gives 2 "both Enter keys, and the first goes up first" "$remove" us +RTRN 300 +KPEN 100 -RTRN 1000 -KPEN
  gives 2 "Enter while a space is held" "$remove" us +SPCE 900 +RTRN 900 -RTRN 300 -SPCE
  gives 1 "a space held while Shift goes down and up" "$remove" us +SPCE 700 +LFSH 700 -LFSH 700 -SPCE
  gives 1 "a space held while the layout changes" "$remove" us +SPCE 700 =de:neo 900 -SPCE
  type us +SPCE 2000 -SPCE & again=$!; sleep 0.8
  gives 3 "three spaces of one keyboard while another holds one" "$remove" de SPCE SPCE SPCE; wait $again
  gives 1 "and then one that is held" "$remove" de +SPCE 1000 -SPCE

  local layout key
  for layout in us:intl/AC11 de/AE12 de:neo/AE12; do
    key=${layout#*/} layout=${layout%/*}
    gives 0 "$layout: three signs made of a dead key and a space" "$remove" $layout $(repeat 3 "$key" SPCE)
    gives 1 "$layout: then a space held down" "$remove" $layout +SPCE 1000 -SPCE
    gives 1 "$layout: a dead key, and Enter held down" "$remove" $layout "$key" +RTRN 1000 -RTRN
    gives 0 "$layout: a dead key and a space that is held" "$remove" $layout "$key" +SPCE 1000 -SPCE
  done
  gives 0 "Compose: a sign that ends with a space" "$remove" us::compose:ralt $(repeat 3 RALT AE11 SPCE)
  gives 0 "Compose: one of your own, held" "$remove" us::compose:ralt RALT AC01 +SPCE 1000 -SPCE
  gives 0 "Compose: a space in the middle of a sign" "$remove" us::compose:ralt $(repeat 3 RALT SPCE AE11) RALT SPCE SPCE RALT +SPCE 900 -SPCE AE11
  gives 0 "Compose: a key of the page in the middle, or at the end" 'Key("n")' us::compose:ralt RALT AB06 +LFSH TLDE -LFSH RALT +LFSH TLDE -LFSH AB06
  gives 0 "Compose: one of your own that ends with Enter" "$remove" us::compose:ralt RALT AB05 RTRN
  gives 2 "Compose: a space that fits nothing before it, and one more" "$remove" us::compose:ralt RALT AB04 SPCE SPCE SPCE
  gives 1 "Compose: then a space held down" "$remove" us::compose:ralt +SPCE 1000 -SPCE
  gives 3 "Neo: three times the Enter on P" "$remove" de:neo $(repeat 3 +LVL5 AB04 -LVL5)
  gives 1 "Neo: that Enter held down" "$remove" de:neo +LVL5 +AB04 1000 -AB04 -LVL5
  gives 1 "Neo: held, and Mod4 goes up first" "$remove" de:neo +LVL5 +AB04 700 -LVL5 900 -AB04
  gives 0 "Neo: the zero on the space bar" "$remove" de:neo +LVL5 SPCE SPCE +SPCE 1000 -SPCE -LVL5
  gives 1 "a key of the page held down" 'Key("n")' us +AB06 1000 -AB06
  gives 3 "and pressed three times" 'Key("n")' us AB06 AB06 AB06

  # The window goes and comes while the key is down.
  before=$(heard "$remove"); type us +SPCE 3000 -SPCE & again=$!; sleep 0.4; toggle gone; sleep 0.3; toggle there launcher; wait $again; sleep 0.3
  got=$(($(heard "$remove") - before)); say "a space held while the window goes and comes: $got of 1" test $got = 1
  gives 1 "and a new one" "$remove" us SPCE

  # In the prompt, and in fields.
  wtype -k Escape; sleep 0.3; wtype '$ a'; type us +SPCE 1000 -SPCE; wtype b; sleep 0.2; type us +RTRN 1000 -RTRN; sleep 0.3
  say "a space held down in the prompt goes on" grep -qE '^ran \$ a {5,}b$' "$said"
  say "and Enter held down runs the line once" test "$(grep -c '^ran \$ a' "$said")" = 1
  page form; wtype -k Tab; sleep 0.2; type us RTRN +RTRN 1000 -RTRN; sleep 0.6
  lines() { grep 'field: "note"' "$said" | tail -1 | grep -oF '\n' | wc -l; }
  say "in a field with more lines two Enters are two lines, also when one is held: $(($(lines) - 1))" test "$(lines)" = 3
  wtype -k Escape; sleep 0.3
  for got in one two three four; do wtype "\$ $got"; sleep 0.2; wtype -k Return; sleep 0.3; done
  wtype -k Down; sleep 0.2; type us +DELE 1000 -DELE; sleep 0.3; wtype -k Return; sleep 0.3; wtype -k Return; sleep 0.3
  say "Delete held down in the log removes one entry" test "$(grep -c '^ran \$ three' "$said")" = 2

  # An input method passes a held key on as let go and pressed, 25 times a second. The log now has one, two, three and three.
  wtype -k Down; sleep 0.2; type us +DELE 600 $(repeat 25 '~DELE' 40) -DELE; sleep 0.3; wtype -k Return; sleep 0.3; wtype -k Return; sleep 0.3
  say "nor does it more often when an input method passes it on" test "$(grep -c '^ran \$ three' "$said")" = 3
  wtype -k Down; sleep 0.2; type us DELE 400 DELE 400; sleep 0.3; wtype -k Return; sleep 0.3; wtype -k Return; sleep 0.3
  say "and two real ones remove two" test "$(grep -c '^ran \$ two' "$said")" = 2
  sample; wtype off; sleep 0.4; type us +RTRN 600 $(repeat 50 '~RTRN' 40) -RTRN; sleep 0.3
  say "an Enter that an input method passes on doesn't answer the question it brought" not grep -qx 'ran off now' "$said"
  type us RTRN; sleep 0.3; say "and the next one does" test "$(grep -cx 'ran off now' "$said")" = 1

  sample; page game
  gives 1 "a game: space held down" 'Key("space")' us +SPCE 1000 -SPCE
  gives 1 "and its other key" 'Key("r")' us +AD04 1000 -AD04
  sample; page screen; before=$(heard 'Key("a")'); type us +AC01 1000 -AC01; got=$(($(heard 'Key("a")') - before))
  say "but a page that gets every key gets it as often as it comes: $got" test $got -gt 5

  # Nothing that is held agrees to a question, wherever the focus goes.
  sample; wtype 'page permissions'; sleep 0.2; type de:neo +LVL5 +AB04 2500 -AB04 -LVL5; sleep 0.2; say "the Enter that brought a question doesn't agree" test "$(heard "$allow")" = 0
  for got in 1 2 3 4; do
    wtype -k Escape; sleep 0.3; wtype 'page permissions'; sleep 0.2; type us RTRN $(repeat 60 DOWN 15 RTRN 15)
  done
  say "nor does somebody who types arrows and Enter on, without a look" test "$(heard "$allow")" = 0
  sleep 0.7
  type us +SPCE 2500 -SPCE & again=$!; sleep 0.8; click 483 313; wait $again; sleep 0.2
  say "a click on a switch while a space is held: only the click counts" test "$(heard "$change")" = 1
  gives 1 "a real one still does it" "$change" us SPCE
  type us +RTRN 2500 -RTRN & again=$!; sleep 0.8; click 483 313; wait $again; sleep 0.2; say "and Enter held down doesn't agree" test "$(heard "$allow")" = 0

  # What comes before the window is on the screen: letters are for the page, but nobody can have seen what an Enter or a space would press.
  if made_for_tests slow; then
    sample --slow 1200; page todo; wtype -k Down -k Down -k Right; sleep 0.2; toggle gone; sleep 0.3; before=$(heard "$remove") got=$(heard 'Key("n")')
    touch "$out/files/toggle"; sleep 0.5; type us SPCE RTRN AB06 SPCE RTRN AB06; until_yes 8 there launcher; sleep 3
    say "Enter and space from before the window is there press nothing" test "$(heard "$remove")" = "$before"
    say "but its own keys arrive: $(($(heard 'Key("n")') - got)) of 2" test "$(heard 'Key("n")')" = $((got + 2))
    gives 1 "and the next space presses" "$remove" us SPCE
    wtype -k Escape; sleep 0.3; page form; wtype -k Tab; sleep 0.2; wtype x; sleep 0.3; toggle gone; sleep 0.3; touch "$out/files/toggle"; sleep 0.5
    type us AC01 RTRN AB05 RTRN AB03 RTRN AC03; until_yes 8 there launcher; sleep 3
    say "four lines typed into a field stay in their order" grep -qF 'a\nb\nc\nd' <(grep 'field: "note"' "$said" | tail -1)
  else echo "  skipped  keys from before the window is there: only a development build can be slow on purpose"; fi
  kill "$pid"; wait "$pid" 2>/dev/null || true; unset XCOMPOSEFILE LC_CTYPE
}
click() { wlrctl pointer move -9999 -9999; wlrctl pointer move $(($1 * 4 / 5)) $(($2 * 4 / 5)); wlrctl pointer click left; } # a pixel of a screenshot
# After a window that hung, the next starts show the prompt and one line, and nothing that comes back by itself: whatever made it hang could do that again.
# In a home of its own. What is on the screen is compared as a picture, below the prompt, where the caret doesn't blink.
folded() (
  made_for_tests hang || { echo "  skipped  starts after a window that hung: only a development build can be told to hang"; return 0; }
  export XDG_STATE_HOME=$out/net/state XDG_DATA_HOME=$out/net/data XDG_CONFIG_HOME=$out/net/config XDG_CACHE_HOME=$out/net/cache XDG_DATA_DIRS=$out/net/none
  local mark=$XDG_STATE_HOME/launcher/unanswered plugin=$XDG_DATA_HOME/launcher/plugins/again shots=$out/net pid=0 n what
  mkdir -p "$plugin" "$XDG_DATA_HOME/applications" "$XDG_DATA_DIRS"; "$root/tools/look-10" "$bin"
  begin() { "$bin/launcher-ui" --seconds 60 --show "$@" 2>> "$out/net/said" & pid=$!; until_yes 10 there launcher || true; sleep 1.5; }
  quits() { "$bin/launcher" quit; until_yes 10 ended $pid || true; }
  enter() { wtype -- "$1"; sleep 0.4; wtype -k Return; sleep "${2:-0.8}"; }
  below() { grim -t ppm - | magick - -crop 1048x640+436+232 +repage "$shots/$1.ppm"; }
  alike() { [[ $(magick compare -metric AE "$shots/$1.ppm" "$shots/$2.ppm" null: 2>&1) =~ ^0( |$) ]]; }
  stored() { cat "$XDG_STATE_HOME"/launcher/* 2>/dev/null | grep -qa "$1"; }
  # Entries on the disk. The typed lines are something else: `clear` leaves them, and says so.
  entries() { [[ $(python3 -I -c 'import sqlite3, sys; print(sqlite3.connect(sys.argv[1]).execute("select count(*) from entry").fetchone()[0])' "$XDG_STATE_HOME/launcher/log.db") == "$1" ]]; }
  # What comes back at each start, one at a time. Each stands for what a feed, a notification or anything else that strangers write can bring.
  manifest() { printf 'id = "again"\nname = "Again"\nversion = "1.0.0"\napi = 1\nmain = "main.lua"\nabout = "Made up"\nevents = ["start"]\n[[command]]\nname = "again"\nabout = "Its page"\n' > "$plugin/plugin.toml"; }
  comes() {
    local does=
    case $1 in
      refused-page) does='page.open { title = "By itself", cards = { { id = "a", text = "From a stranger" } } }';; # No plugin may do that. The log says so.
      status) does='status("From a stranger", { tone = "warn" })';;
      entry) does='log("From a stranger")';;
    esac
    printf 'on("start", function() %s end)\ncommand("again", function() page.open { title = "Asked for", cards = { { id = "a", text = "An answer" } } } end)\n' \
      "$does" > "$plugin/main.lua"
  }
  manifest; comes nothing

  begin; enter 'plugin allow again'; enter 'clear'; quits
  say "quit leaves no mark" not test -e "$mark"
  begin; below usual; kill -9 $pid; until_yes 5 ended $pid || true
  say "nor does an end by force" not test -e "$mark"
  begin --hang 3; until_yes 14 ended $pid || true
  say "a window that hung does" test -e "$mark"
  begin; below folded; wtype zzzz; sleep 0.8; below typed; quits
  say "the next start is another one" not alike usual folded
  say "and nobody has read the line, so the mark stays" test -e "$mark"

  local app=$XDG_DATA_HOME/applications/netprobe.desktop
  for what in refused-page status entry app log; do
    comes "$what"
    case $what in
      app) printf '[Desktop Entry]\nType=Application\nName=Netprobe\nExec=true\n' > "$app"; rm -f "$mark"; begin; enter 'pin netprobe'; enter clear; quits;;
      log) rm -f "$mark" "$app"; begin; enter clear; enter '$ echo in-the-log'; quits;;
    esac
    rm -f "$mark"; begin; below "usual-$what"; quits
    touch "$mark"; begin; below "folded-$what"; wtype zzzz; sleep 0.8; below "typed-$what"; wtype -k Escape; quits
    say "$what: usually it is there" not alike usual "usual-$what"
    say "$what: and after a window that hung it isn't" alike folded "folded-$what"
    say "$what: also not while something is typed" alike typed "typed-$what"
  done

  # Now the log has one entry. Several starts in a row that hang, also one in which the user wanted to see everything.
  for n in 1 2 3; do
    begin --hang 4; below "again-$n"; if ((n == 2)); then wtype -k Down; fi; until_yes 14 ended $pid || true
    say "start $n in a row that hangs: folded" alike folded "again-$n"; say "start $n: the mark stays" test -e "$mark"
  done
  begin; below again-4; wtype -k Down; sleep 0.8; below open; kill -9 $pid; until_yes 5 ended $pid || true
  say "the one after them is folded too" alike folded again-4
  say "Down shows the log and all else" alike usual-log open
  say "ended too soon after that, the mark stays" test -e "$mark"
  begin; wtype -k Down; say "after a few seconds that went well it goes" until_yes 7 not test -e "$mark"; below open-2; quits
  begin; below usual-again; quits; say "and everything is as before" alike usual-log usual-again

  # What the user asks for is there: a page, what a line shows, and what a private one shows, which reaches no disk.
  touch "$mark"; comes nothing; begin; enter again 1.2; below asked; wtype -k Escape; sleep 0.4
  say "a page that was asked for comes" not alike folded asked
  enter '$ echo kept-word'; below ran; say "so does what a line shows" not alike folded ran
  enter ' $ echo secret-word'; say "the first is on the disk" until_yes 5 stored kept-word; say "the private one isn't" not stored secret-word
  say "nobody has asked for the rest" test -e "$mark"
  enter clear; say "clear empties the log, on the disk too" until_yes 5 entries 0
  say "and then everything else comes back, and the mark goes" until_yes 7 not test -e "$mark"; quits

  # Another session of the user hangs while this one works, and later that one starts again.
  comes nothing; begin; touch "$mark"; enter '$ echo other-session'; below other; quits
  begin; below other-folded; wtype -k Down; say "the mark of another session: folded once, and gone after Down" until_yes 7 not test -e "$mark"; quits
  say "that start was folded" alike folded other-folded

  # What the user has asked to be told, where nobody shows notifications: the window says it, but no names. A timer that still counts isn't news, and
  # Ctrl+C stops nothing that nobody sees.
  comes nothing
  told() { rm -f "$mark"; begin; enter "$1"; enter clear "$2"; quits; touch "$mark"; begin; sleep "$3"; below "$4"; }
  told "alarm in 2s up" 4 0 rings-1; say "an alarm rings: one more line" not alike folded rings-1
  wtype -M ctrl -k c -m ctrl; sleep 0.8; below stopped; say "Ctrl+C stops it" alike folded stopped; quits
  begin; below stopped-2; quits; say "for good, and all else is still folded" alike folded stopped-2
  told "alarm in 2s something-else" 4 0 rings-2; wtype -M ctrl -k c -m ctrl; sleep 0.8; quits; say "the line is the same for each alarm" alike rings-1 rings-2
  told "remind in 6s milk" 0.8 6 off-1; quits; say "a reminder went off: another line" not alike folded off-1; say "not the one of an alarm" not alike rings-1 off-1
  told "timer 7s tea" 0.8 6 off-2; quits; say "the same for a timer" alike off-1 off-2
  told "timer 9m counts" 0.8 0 counts; wtype -M ctrl -k c -m ctrl; sleep 0.8; quits; say "one that still counts: nothing" alike folded counts
  say "Ctrl+C hasn't stopped it" grep -q counts "$XDG_STATE_HOME/launcher/timers.json"
  rm -f "$mark"; begin; enter "timer stop"; quits

  # They also ring as always, as a notification on a bus of our own.
  if command -v dbus-daemon dbus-monitor > /dev/null; then
    export DBUS_SESSION_BUS_ADDRESS=unix:path=$out/net/bus
    dbus-daemon --session --nofork --nopidfile --address="$DBUS_SESSION_BUS_ADDRESS" 2> /dev/null & n=$!; until_yes 5 test -S "$out/net/bus" || true
    dbus-monitor --session "interface='org.freedesktop.Notifications'" > "$out/net/rang" 2>&1 & what=$!; sleep 0.5
    # Nobody shows notifications here. That the launcher asks whether somebody does is how a ringing timer is heard.
    begin; enter 'timer 9s'; quits; touch "$mark"; begin; say "nothing rings yet" not grep -q GetCapabilities "$out/net/rang"
    say "a timer rings after such a start" until_yes 14 grep -q GetCapabilities "$out/net/rang"
    sleep 0.5; below rang; say "and its entry waits in the log" alike off-1 rang
    quits; kill $what $n
  else echo "  skipped  a timer that rings: no dbus-daemon here"; fi
)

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
"$root/tools/nested" -t $((950 + rounds * 16)) -o "${OUTPUTS:-1}" -c "$out/nested.toml" -- bash "$self" inside > "$out/said" 2>&1 || true
grep -E '^  (ok|FAIL|round|skipped)' "$out/said" || true
grep -q '^the end$' "$out/said" || { echo "  FAIL  it stopped before the end: $out/said"; exit 1; }
! grep -q FAIL "$out/said"
