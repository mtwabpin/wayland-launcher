#!/usr/bin/env bash
# Do the settings under [window] do what they say? The real program with a home of its own for each part, driven with real keys in a throwaway compositor.
# Edges and heights are measured in pictures of it. Says ok or FAIL for each point.
#   crates/ui/window.sh [folder for pictures]      after `tools/build`
# ONLY="width place": only these parts. Each has a compositor of its own and needs nothing from the others.
# UI_BIN: a folder with other programs to test, also a package.
set -euo pipefail
self=$(readlink -f "${BASH_SOURCE[0]}") root=$(cd "$(dirname "$self")/../.." && pwd)
: "${TMPDIR:=/tmp}"; export bin=${UI_BIN:-$root/drops/build}; [[ -d $bin/bin ]] && bin=$bin/bin
limit=90 # Seconds for one part.
parts=(width place moving enter empty dip dip_log log trouble seen far lines status order scale1 scale125 scale15 scale2 small)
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
    # Every second time it moves again before the window in the new place is there.
    to=(top); ((i % 2)) || to=(middle top middle top middle)
    moves 0.0$((i % 7)) "${to[@]}" & wtype -d 8 "\$ echo $i-$all >> $shots/arrived" -k Return; wait $!
    if until_yes 3 grep -qx -- "$i-$all" "$shots/arrived"; then whole=$((whole + 1)); else echo "  round $i: $(tail -1 "$shots/arrived")"; shot "round-$i"; wtype -M ctrl a -m ctrl -k BackSpace; fi
  done
  say "typed into the prompt while the window moves: $whole of $rounds lines arrive whole" test $whole = $rounds
  # The field on the page `settings`, which shows what was typed so far.
  line "settings" 1; choose place middle; whole=0
  for i in 1 2 3 4 5 6; do
    to=(top); ((i % 2)) || to=(top middle top middle top)
    wtype -M ctrl a -m ctrl -k BackSpace; sleep 0.5; wtype "never found $i"; sleep 0.8; shot field
    wtype -M ctrl a -m ctrl -k BackSpace; sleep 0.5
    moves 0 "${to[@]}" & wtype -d 15 "never found $i"; wait $!; choose place middle 0.8
    if same field "field-$i"; then whole=$((whole + 1)); fi
  done
  say "typed into a field of a page: $whole of 6 texts are whole" test $whole = 6
  end; sleep 0.2; wtype end -k Return; sleep 0.3
  say "nothing went to the program below: $(tr -d '\0' < "$shots/below")" test "$(tr -d '\0\n' < "$shots/below")" = end
}

# Moved is not hidden. Enter starts what was typed before it, and once: also when it is pressed twice, before the results are there, and while the window
# moves again and again. What was typed before it was hidden never reaches the next window, wherever that one opens.
enter() {
  local i to count whole=0 at=$XDG_DATA_HOME/launcher/plugins/knock; mkdir -p "$at"
  printf '[Desktop Entry]\nType=Application\nName=Broken test\nExec=/nowhere/broken\n' > "$XDG_DATA_HOME/applications/broken.desktop"
  printf '%s\n' 'id = "knock"' 'name = "Knock"' 'version = "1.0.0"' 'api = 1' 'main = "main.lua"' 'about = "Made up"' '[search]' 'why = "Made up"' \
    '[[command]]' 'name = "knocks"' 'about = "How often, and begins anew"' > "$at/plugin.toml"
  printf '%s\n' 'search(function(text) if text == "knock" then return { { title = "Knock once", data = "x", score = 900 } } end end)' \
    'on("activate", function() store.set("n", (store.get("n") or 0) + 1) end)' 'command("knocks", function() print("knocked " .. (store.get("n") or 0)) store.set("n", 0) end)' > "$at/main.lua"
  begin
  for ((i = 1; i <= 12; i++)); do
    to=(top middle); ((i % 2)) || to=(middle top middle top); rm -f "$shots/started"
    moves 0.0$((i % 9)) "${to[@]}" & wtype -d 5 zebra -s $((i % 4 * 30 + 1)) -k Return -k Return; wait $!; until_yes 3 not mapped || true; sleep 0.6
    count=$(grep -c started "$shots/started" 2>/dev/null || true); if [[ $count == 1 ]]; then whole=$((whole + 1)); else echo "  round $i: ${count:-0} starts"; shot "enter-$i"; fi; show
  done
  say "Enter twice while it moves starts the program once: $whole of 12" test $whole = 12; whole=0
  # That one hides the window soon. A row that leaves it there gives the second Enter all the time it needs, in the new place.
  "$bin/launcher" run --wait "plugin allow knock" > /dev/null
  for to in top middle top middle; do
    wtype -M ctrl a -m ctrl -k BackSpace; wtype knock; sleep 0.6; wtype -k Return; choose place $to 0.12; wtype -k Return; sleep 0.8; shot "knock-$to"
    count=$("$bin/launcher" run --wait knocks | grep -o 'knocked [0-9]*' || true); if [[ $count == "knocked 1" ]]; then whole=$((whole + 1)); else echo "  to $to: ${count:-no answer}"; fi
  done
  say "a second Enter in the new place doesn't start it again: $whole of 4" test $whole = 4; whole=0
  # But Enter isn't lost for good after something that can't start.
  rm -f "$shots/started"; wtype -M ctrl a -m ctrl -k BackSpace; wtype broken; sleep 0.6; wtype -k Return; sleep 0.5; "$bin/launcher" show; sleep 0.3; shot broken
  wtype -M ctrl a -m ctrl -k BackSpace; wtype zebra; sleep 0.5; wtype -k Return; say "after a program that isn't there the next one starts" until_yes 3 test -e "$shots/started"; sleep 0.5; show
  end; made_for_tests || { echo "  skipped  hidden or moved while it opens: only a development build can be slow on purpose"; return 0; }
  # The window is still opening here when all of this happens, so nothing but the times tells which letters are for it.
  "$bin/launcher-ui" --seconds 40 --slow 600 >> "$shots/log-$part" 2>&1 & pid=$!; until_yes 10 "$bin/launcher" status; sleep 0.5
  local hidden=0 moved=0 place=middle other
  for i in 1 2 3 4; do
    other=$place; [[ $place == top ]] && place=middle || place=top
    rm -f "$shots/clean"; "$bin/launcher" show; wtype -d 5 lost; "$bin/launcher" hide; moves 0 $place; "$bin/launcher" show; wtype -d 5 "\$ touch $shots/clean" -k Return
    if until_yes 5 test -e "$shots/clean"; then hidden=$((hidden + 1)); else shot "hidden-$i"; fi; "$bin/launcher" hide; await 5 not mapped; sleep 0.8
    rm -f "$shots/clean"; "$bin/launcher" show; wtype -d 5 "\$ touch"; moves 0 $other $place; wtype -d 5 " $shots/clean" -k Return
    if until_yes 5 test -e "$shots/clean"; then moved=$((moved + 1)); else shot "moved-$i"; fi; "$bin/launcher" hide; await 5 not mapped; sleep 0.8
  done
  say "typed before it was hidden, it isn't in the next window: $hidden of 4" test $hidden = 4
  say "typed before it moved, it is: $moved of 4" test $moved = 4; end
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

# What is off takes no space, and nothing flickers when the first letter comes and goes.
empty() {
  export LAUNCHER_TRACE=1
  begin 'keys = false'; local alone; alone=$(high alone)
  is "with everything off the prompt is alone, without a line below it" 0 "$(strokes alone)" 0
  wtype -k Tab; sleep 0.1; wtype -k Return; sleep 0.4
  say "Tab and Enter do nothing there" not test -e "$shots/started"
  steady "from the prompt alone"
  end; begin; local both; both=$(high both)
  is "with the last line there is one line between them" 1 "$(strokes both)" 0
  steady "from the prompt and the last line"
  # Last lines are about as high as their letters.
  say "and no space: $alone and $both high" near 37 $((both - alone)) 3
  line '12 * 7.5'; steady "with a log that has something in it"
  hide; mark; show zebr
  say "opened with a text, it grows once: $(frames | cut -d' ' -f3 | uniq | xargs)" once
  end
}
# The first letter and back, five times: only the empty prompt and results of the text that is there.
steady() {
  sleep 0.3; mark
  for _ in 1 2 3 4 5; do wtype z; sleep 0.25; wtype -k BackSpace; sleep 0.25; done
  local seen; seen=$(frames | sort | uniq -c | sed 's/^ *//' | paste -sd,)
  say "$1 to the first letter and back: $seen" two_kinds
}
two_kinds() { [[ $(frames | sort -u | wc -l) == 2 ]] && frames | grep -q empty && frames | grep -q 'results [1-9]' && not frames_with old; }
once() { [[ $(frames | sort -u | wc -l) -le 2 ]] && not frames_with empty && not frames_with old && frames_with results; }
frames_with() { frames | grep -q "$1"; }

# A line empties the prompt before its page or its answer is there. The window mustn't be low in between.
dip() {
  export LAUNCHER_TRACE=1
  begin 'log = "off"'; held_for off 5 settings status '12*7' '$ seq 9' help
  # It ends by itself, also when nothing comes.
  wtype -- '$ sleep 2'; sleep 0.4; wtype -k Return; sleep 0.4; shot runs; say "a line that says nothing yet has its own height soon" test "$(tall)" -lt 160
  end
}
# With a full log below the prompt it's the other way round.
dip_log() {
  export LAUNCHER_TRACE=1; local n
  for n in whole last; do begin "log = \"$n\""; line '$ seq 9'; line '$ seq 12'; hide; show; held_for $n 3 settings status '12*7' help; end; done
}
# held_for <what the log shows> <rounds> <line>..: from its results to its page or answer the window is never lower than both, nor higher.
held_for() {
  local log=$1 rounds=$2 text before round bad; shift 2
  for text in "$@"; do
    bad=0
    for ((round = 0; round < rounds; round++)); do
      wtype -- "$text"; sleep 0.4; before=$(tall); mark; wtype -k Return; sleep 0.7
      frames | awk -v before="$before" '{ split($1, size, "x"); all[NR] = size[2] + 0 }
        END { end = all[NR]; for (i = 1; i < NR; i++) if ((all[i] < before && all[i] < end) || (all[i] > before && all[i] > end)) exit 1 }' ||
        { bad=$((bad + 1)); [[ $bad -gt 1 ]] || echo "        $before, then $(frames | cut -d' ' -f1,2 | uniq | tr '\n' ',')"; }
      wtype -k Escape; sleep 0.2; hide; show; [[ $(now | cut -d' ' -f2) != page ]] || { wtype -k Escape; sleep 0.3; }
    done
    say "log $log, “$text”: never lower or higher than both before and after, in $rounds rounds" test $bad = 0
  done
}

# Only the last entry, or none. The Down key brings the whole log. The entries have 3, 1 and 5 lines, so their heights tell them apart.
log() {
  export LAUNCHER_TRACE=1; local none one three five whole
  begin 'log = "off"'; none=$(tall)
  line '$ seq 3'; three=$(tall); say "off: what the user runs shows its answer" test "$three" -gt $((none + 60))
  hide; show; is "until the window hides" "$none" "$(tall)" 0
  line '$ seq 1'; one=$(tall); say "and nothing from before" test "$one" -lt "$three"
  line '$ seq 5'; say "but the next one doesn't take its place" test "$(tall)" -gt $((three + 60)); hide; show
  wtype -k Down; sleep 0.3; whole=$(tall); shot down
  say "Down brings the whole log" test "$whole" -gt $((none + one + three - 2 * none + 100))
  wtype -k Delete; sleep 0.4; say "and has chosen the newest entry, which Delete removes" test "$(tall)" -lt $((whole - 80))
  whole=$(tall); wtype -k Escape; sleep 0.2; is "it stays whole without a chosen one" "$whole" "$(tall)" 0
  wtype -k Escape; await 3 not mapped; show; is "until the window hides" "$none" "$(tall)" 0

  # Something that runs out of sight.
  line "\$ echo \$\$ > $shots/runs; exec sleep 40"; local runs; runs=$(< "$shots/runs")
  hide; show; wtype -M ctrl -k c -m ctrl; sleep 0.4; say "Ctrl+C doesn't stop what nobody sees" kill -0 "$runs"
  wtype -k Down; sleep 0.3; wtype -M ctrl -k c -m ctrl; say "but it stops what Down has brought" until_yes 3 not kill -0 "$runs"

  choose log last; line '$ seq 5'; five=$(tall); line '$ seq 1'
  is "last: what the user runs takes the place of the one before" "$one" "$(tall)" 0
  hide; show; is "and is there again in the next window" "$one" "$(tall)" 0
  # An entry of the launcher itself: a setting that it doesn't know.
  sed -i 's/^glass = 0/glass = 0\nnonsense = 1/' "$XDG_CONFIG_HOME/launcher/config.toml"; sleep 1
  is "one that comes meanwhile waits, and as something is wrong, a line tells of it" $((one + 40)) "$(tall)" 0
  hide; show; shot settings; say "for the next window" test "$(tall)" != $((one + 40))
  line '$ seq 5'; is "and gives way to the user" "$five" "$(tall)" 0
  line /seq; sleep 0.3; shot search; say "a search finds what isn't shown" test "$(tall)" -gt "$five"
  wtype -k Escape; sleep 0.3; wtype -k Escape; sleep 0.3; is "and leaves the last entry" "$five" "$(tall)" 0
  line settings 1; say "a page opens" test "$(now | cut -d' ' -f2)" = page; shot page
  wtype -k Escape; sleep 0.4; shot after; say "and what is there after it is short" test "$(tall)" -le "$five"
  line 'log all'; say "“log all” brings it all" test "$(tall)" -gt "$five"
  line clear; is "“clear” leaves nothing" "$none" "$(tall)" 0
  end
}
# What has failed out of sight is told in one line below the prompt, while the log isn't there as a whole.
trouble() {
  export LAUNCHER_TRACE=1; local none told; touch "$shots/bad"
  begin 'log = "off"'; none=$(tall); hide
  "$bin/launcher" run "\$ sleep 0.5; test ! -e $shots/bad" > /dev/null || true; sleep 1.2; show; shot one; told=$(tall)
  say "a line that failed while the window was hidden is told in one line" near $((none + 38)) "$told" 6
  wtype z; sleep 0.3; wtype -k BackSpace; sleep 0.3; is "also after something was typed" "$told" "$(tall)" 0
  hide; show; is "and in the next window" "$told" "$(tall)" 0
  wtype -k Down; sleep 0.3; shot down; say "Down brings the log" test "$(tall)" -gt "$((told + 20))"
  hide; show; is "and then it is told no more" "$none" "$(tall)" 0; hide
  local again="\$ sleep 0.5; test ! -e $shots/bad"
  "$bin/launcher" run "$again" > /dev/null || true; "$bin/launcher" run '$ sleep 0.5; exit 3' > /dev/null || true; sleep 1.2; show; shot two
  is "two of them take one line too" "$told" "$(tall)" 0; hide
  rm "$shots/bad"; "$bin/launcher" run "$again" > /dev/null; sleep 1; show; shot better
  is "the other one is still told when one of them works" "$told" "$(tall)" 0
  wlrctl pointer move -9999 -9999; wlrctl pointer move $((540 + 60)) $(($(top) + 70)); wlrctl pointer click left; sleep 0.4; shot clicked
  say "a click on it brings the log" test "$(tall)" -gt "$((told + 20))"; hide
  "$bin/launcher" run '$ sleep 0.5; exit 4' > /dev/null || true; sleep 1.2; show; is "a new one is told" "$told" "$(tall)" 0
  line clear; is "“clear” takes it away" "$none" "$(tall)" 0; hide

  "$bin/launcher" run 'alarm in 2s up' > /dev/null; sleep 3.5; show; shot rings; say "an alarm that rings is told" test "$(tall)" = "$told"
  wtype -M ctrl -k c -m ctrl; sleep 0.6; is "and Ctrl+C stops it" "$none" "$(tall)" 0
  end
}

# Told until the user can have seen it, and no longer.
seen() {
  export LAUNCHER_TRACE=1; local none told
  begin 'log = "off"'; none=$(tall)
  line '$ exit 5'; hide; show; is "a line that failed on the screen isn't told" "$none" "$(tall)" 0
  line '$ sleep 1.5; exit 6' 0.3; line status; say "a page is open" test "$(now | cut -d' ' -f2)" = page; sleep 1.5; hide
  show; wtype -k Escape; sleep 0.4; shot page; told=$(tall) # The page has stayed.
  say "one that failed behind a page is told" near $((none + 38)) "$told" 6
  wtype -k Down; sleep 0.3; hide; show; is "until Down" "$none" "$(tall)" 0
  line '$ sleep 1.5; exit 7' 0.3; wtype help; sleep 1.8; hide; show; is "one that failed behind results is told as well" "$told" "$(tall)" 0
  wtype -k Down; sleep 0.3; hide
  # A line that begins with a space, and one that may be a password for another window. The first one fails at once, without a time in between.
  "$bin/launcher" run ' $ exit 81' > /dev/null || true; sleep 0.6; show; shot private; is "a private one is told" "$told" "$(tall)" 0
  wtype -k Down; sleep 0.3; hide
  "$bin/launcher" run hunter2 > /dev/null || true; sleep 0.6; show; is "one with a command that nobody knows too" "$told" "$(tall)" 0
  say "but not which they were" same private unknown; wtype -k Down; sleep 0.3; hide
  "$bin/launcher" run '$ exit 83' > /dev/null || true; sleep 0.6; show; is "any other one is told" "$told" "$(tall)" 0; say "with its text" not same private other
  end

  # What is wrong here lasts, and `clear` takes the entry about it away.
  mkdir -p "$XDG_STATE_HOME/launcher"; rm -f "$XDG_STATE_HOME/launcher/"log.db*; head -c 9000 /dev/zero | tr '\0' x > "$XDG_STATE_HOME/launcher/log.db"
  begin 'log = "off"'; is "a log that can't be opened is told" "$told" "$(tall)" 0; line clear; shot cleared; is "also when the log has nothing about it" "$told" "$(tall)" 0
  wtype -k Down; sleep 0.3; is "Down puts it away" "$none" "$(tall)" 0; hide; show; is "and it stays away" "$none" "$(tall)" 0
  end
}

# What is far down in the log was on no screen, and what nobody has seen is told after a restart too.
far() {
  export LAUNCHER_TRACE=1; local none told l t w h at=$XDG_STATE_HOME/launcher/untold; rm -f "$shots/ran"
  begin 'log = "off"'; none=$(tall); hide; run "\$ echo one >> $shots/ran; exit 3"; many; run "\$ echo two >> $shots/ran; exit 3"; many; show; told=$(tall); shot told
  say "two that failed long ago are told in one line" near $((none + 38)) "$told" 6
  wtype -k Down; sleep 0.5; shot down; wtype -k Return; sleep 0.6; wtype -k Return; sleep 0.8
  say "Down has chosen the one that the line was about" test "$(tr '\n' ' ' < "$shots/ran")" = "one two two "
  hide; show; is "the other one is told in the next window" "$told" "$(tall)" 0; shot other
  hide; end; say "its number is kept, and nothing else" test "$(tr -d '0-9' < "$at" | wc -c)" = 1
  begin 'log = "off"'; is "it is told after a restart" "$told" "$(tall)" 0; shot restart
  wtype -k Down; sleep 0.5; shot restart-down; read -r l t w h <<< "$(edges restart-down)"
  say "Down shows it at the end of the log, with its red line" less G restart-down $((w - 40))x$((h - 100))+$((l + 20))+$((t + 54)); wtype -k Return; sleep 0.6; wtype -k Return; sleep 0.8
  say "and Down chooses it" test "$(tail -n 1 "$shots/ran")" = one; say "then the file is gone" test ! -e "$at"
  end; begin 'log = "off"'; is "and nothing is told any more" "$none" "$(tall)" 0
  hide; run hunter2; say "a line that isn't saved leaves no number" test ! -e "$at"; run '$ exit 3'; say "another one does" test -s "$at"
  choose log whole; say "with the whole log nobody needs it" test ! -e "$at"

  # In a narrow window the line gives way, and not the word behind it. Before the 74 pixels of “↓ shows it” there are the 50 of “failed”, in yellow.
  choose log off; choose width 480; run "\$ exit 3 # $(printf 'word %.0s' {1..30})"; show; shot narrow; read -r l t w h <<< "$(edges narrow)"
  is "in a narrow window it is one line as well" "$told" "$h" 0
  say "and says that it failed" less B narrow 40x24+$((l + w - 18 - 74 - 10 - 42))+$((t + 60)); say "after the line itself, which isn't yellow" not less B narrow 60x24+$((l + 60))+$((t + 60))
  end
}
# less <G or B> <picture> <where>: something there has much less of it than of red. Without blue it is yellow or red, without green red.
less() {
  awk '{ exit !($1 > 0.4) }' <<< "$(magick "$shots/$part-$2.png" -crop "$3" +repage \( -clone 0 -channel R -separate +channel \) \( -clone 0 -channel "$1" -separate +channel \) \
    -delete 0 -compose MinusSrc -composite -format '%[fx:maxima]' info:)"
}
# From outside, while the window is hidden.
run() { "$bin/launcher" run "$1" > /dev/null || true; sleep 0.5; }
many() { local i; for i in {1..15}; do "$bin/launcher" run "\$ seq $i $((i + 3))" > /dev/null; done; sleep 0.5; }

# Where the lines of plugins are. The made-up program has five of them.
lines() {
  made_for_tests || { echo "  skipped  lines that are made up: only a development build has them"; return; }
  export LAUNCHER_TRACE=1 SAMPLE_GLASS=0 SAMPLE_WINDOW="apps=off hints=false log=off lines=page"; local none alone; mkdir -p "$shots/files"
  "$bin/launcher-ui" --seconds $((limit - 5)) --show --sample "$shots/files" >> "$shots/log-$part" 2>&1 & pid=$!; await 10 mapped; sleep 0.5
  none=$(tall); again none; local before; before=$(last_line none)
  line '$ status 5'; again page
  is "page: they take no space" "$none" "$(tall)" 0; say "but the last line has one more key" test "$(last_line page)" != "$before"
  line '$ window lines_off=backup'; again some; say "also when one of them is off" test "$(last_line some)" = "$(last_line page)"
  line '$ window lines=bottom'; line '$ status 5'; again bottom
  is "bottom: no space either" "$none" "$(tall)" 0; say "the first one that isn't off is at the right" test "$(colors right bottom)" -gt 1
  wtype z; sleep 0.4; shot typed; say "also below results" test "$(colors right typed)" -gt 1; wtype -k BackSpace; sleep 0.3
  line '$ status 0'; again gone; is "without one there are only the keys" 1 "$(colors right gone)" 0
  say "which are where they were" test "$(last_line bottom left)" = "$(last_line gone left)"
  line '$ window keys=false'; again alone; alone=$(tall)
  line '$ status 5'; again only; is "without keys the last line is there for one of them" "$none" "$(tall)" 0
  line '$ status 0'; again alone; is "and only for that" "$alone" "$(tall)" 0
  line '$ window lines=log'; line '$ status 5'; again log; say "log: they are above the log" test "$(tall)" -gt $((alone + 80))
}
# The same with real plugins, and the way to the page that has all lines.
status() {
  export LAUNCHER_TRACE=1; plugin rain "Dry until 18:00"; plugin mail "4 new messages, and so much more about them that no line of any width could hold it all, not even a very wide one"
  # They show it when the launcher starts, and may do that only from the next time on.
  begin; local id; for id in rain mail; do "$bin/launcher" run --wait "plugin allow $id" > /dev/null; done; end
  begin 'log = "off"'; sleep 2; hide; show; local none; none=$(tall); shot page; choose lines_off "mail rain"; hide; show; shot off
  say "page: the last line has one more key, but not for those that are off" test "$(last_line page)" != "$(last_line off)"
  choose lines bottom; hide; show; shot bottom; is "bottom: nor is one of them there" 1 "$(colors right bottom)" 0
  choose lines_off rain; hide; show; shot long; is "a long one takes no second line" "$none" "$(tall)" 0
  local at; at=($(edges long)); say "and leaves room for the keys" test "$(last_line long left)" = "$(last_line bottom left)"
  wlrctl pointer move -9999 -9999; wlrctl pointer move $((at[0] + at[2] - 60)) $((at[1] + at[3] - 18)); wlrctl pointer click left; sleep 1; shot clicked
  say "a click on it opens the page" test "$(now | cut -d' ' -f2)" = page; wtype -k Escape; sleep 0.4; say "which closes again" test "$(now | cut -d' ' -f2)" = empty

  # A line that does something is above the log and below the line of trouble, which promises that Down shows what has failed.
  local at=$XDG_DATA_HOME/launcher/plugins/rain; printf '[[command]]\nname = "wet"\nabout = "Made up"\n' >> "$at/plugin.toml"; rm -f "$shots/ran"
  printf 'command("wet", function() return "It rains" end)\non("start", function() status("Dry until 18:00", { run = { "wet" } }) end)\n' > "$at/main.lua"
  "$bin/launcher" run --wait "plugin allow rain" > /dev/null; "$bin/launcher" run --wait "config reset window.lines_off" > /dev/null; choose lines log; end
  begin 'log = "off"'; sleep 2; hide; run "\$ echo ran >> $shots/ran; exit 3"; show; shot both
  wtype -k Down; sleep 0.4; shot down; wtype -k Return; sleep 0.6; wtype -k Return; sleep 0.8
  say "Down and Enter are about the line that failed, not about that of a plugin" test "$(grep -c ran "$shots/ran")" = 2
  hide; show; local before; before=$(tall); wtype -k Down; sleep 0.3; shot plugin; wtype -k Return; sleep 0.8; shot wet
  say "without such a line they are about that of a plugin, as before" test "$(tall)" -gt $((before + 40)); say "and nothing else ran" test "$(grep -c ran "$shots/ran")" = 2
  end
}
# A slow plugin finds something that comes in above the result that is marked.
order() {
  made_for_tests || { echo "  skipped  a slow result that is made up: only a development build has it"; return; }
  export LAUNCHER_TRACE=1 SAMPLE_GLASS=0; mkdir -p "$shots/files"
  late order=plugins; say "with an order Enter does what was marked" grep -q "^activated Firefox" "$shots/log-$part"
  late log=whole; say "without one the best is marked, as before" test "$(grep -c "^activated" "$shots/log-$part")" = 1
}
late() {
  SAMPLE_WINDOW="apps=off hints=false $1" "$bin/launcher-ui" --seconds 20 --show --sample "$shots/files" >> "$shots/log-$part" 2>&1 & pid=$!; await 10 mapped; sleep 0.5
  wtype firef; sleep 0.6; shot "$1-before"; say "$1: one result at first" test "$(now | cut -d' ' -f3)" = 1
  sleep 0.8; shot "$1-after"; say "then the one of a plugin" test "$(now | cut -d' ' -f3)" = 2
  wtype -k Return; sleep 0.5; kill $pid; wait $pid || true; await 3 not mapped
}
# A plugin that is made up: its id, and the line that it shows.
plugin() {
  local at=$XDG_DATA_HOME/launcher/plugins/$1; mkdir -p "$at"
  printf '%s\n' "id = \"$1\"" "name = \"${1^}\"" 'version = "1.0.0"' 'api = 1' 'main = "main.lua"' 'about = "Made up"' 'events = ["start"]' > "$at/plugin.toml"
  printf 'on("start", function() status("%s") end)\n' "$2" > "$at/main.lua"
}
# Without the answer of the last line that was run.
again() { touch "$shots/files/toggle"; await 3 not mapped; touch "$shots/files/toggle"; await 3 mapped; sleep 0.4; shot "$1"; }
# The last line in a picture, or its left or right part: whether two are the same, and how many colors are in it.
last_line() { cut_last "${2:-all}" "$1" | magick - -format '%#' info:; }
colors() { cut_last "$1" "$2" | magick - -format '%k' info:; }
cut_last() {
  local at; at=($(edges "$2")); local w=$((at[2] - 40)) x=$((at[0] + 20)) y=$((at[1] + at[3] - 32))
  case $1 in left) w=280;; right) x=$((x + w - 160)) w=160;; esac
  magick "$shots/$part-$2.png" -crop "${w}x26+$x+$y" +repage png:-
}

# What the last frame shows, and how high it is.
now() { marked=0; frames | tail -1; }
tall() { now | sed 's/^[0-9]*x\([0-9]*\) .*/\1/'; }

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
# Another place, and at once the next one: moves <seconds before the first> top middle
moves() { sleep "$1"; for to in "${@:2}"; do "$bin/launcher" run "config window.place $to" > /dev/null; done; }
line() { wtype -- "$1"; sleep 0.3; wtype -k Return; sleep "${2:-0.6}"; }

# A picture, and where the panel is in it: "<left> <top> <width> <height>" in the pixels of a screen with the scale 1. The wallpaper is white, the shadow makes it
# half as bright at most, and the panel is dark.
shot() { grim "$shots/$part-$1.png"; }
box() { shot "${1:-now}"; edges "${1:-now}"; }
# The same in a picture that is there.
edges() {
  magick "$shots/$part-$1.png" -colorspace gray -threshold 35% -format '%@' info: | tr 'x+' '  ' |
    awk -v s="$scale" '{ r = 1 / s; printf "%.0f %.0f %.0f %.0f\n", $3 * r, $4 * r, $1 * r, $2 * r }'
}
left() { box "$@" | cut -d' ' -f1; }
top() { box "$@" | cut -d' ' -f2; }
wide() { box "$@" | cut -d' ' -f3; }
high() { box "$@" | cut -d' ' -f4; }

# What the window has drawn since `mark`: "840x103 empty", "840x300 results 5".
mark() { marked=$(wc -l < "$shots/log-$part"); }
frames() { tail -n +$((marked + 1)) "$shots/log-$part" | sed -n 's/.* panel \([0-9]*x[0-9]* .*\)/\1/p'; }
# So many lines go across the panel in this picture, between its edges. At the right side, where no text is.
strokes() {
  local at; at=($(edges "$1")); local w=$((at[2] * scale)) h=$((at[3] * scale)) x=$((at[0] * scale)) y=$((at[1] * scale))
  magick "$shots/$part-$1.png" -crop "1x$((h - 6))+$((x + w - 12))+$((y + 3))" +repage txt:- | awk 'NR > 1 { if (NR > 2 && $3 != before) n++; before = $3 } END { print int(n / 2) }'
}
# ends <picture> <letters>: at the right end of the last line is only the background. Letters that are cut off would reach it.
ends() {
  local l t w h z=$2; read -r l t w h <<< "$(box "$1")"
  local crop; crop=$(awk -v l="$l" -v t="$t" -v w="$w" -v h="$h" -v z="$z" -v s="$scale" 'BEGIN { printf "%dx%d+%d+%d", 13 * z * s, 16 * z * s, (l + w - 3 - 13 * z) * s, (t + h - 27 * z) * s }')
  [[ $(magick "$shots/$part-$1.png" -crop "$crop" +repage -format '%k' info:) == 1 ]]
}
# Does it look as in that picture, but for a caret that blinks? Takes the second one now. Without a number from `compare` it is a no.
same() { shot "$2"; (($({ magick compare -metric AE "$shots/$part-$1.png" "$shots/$part-$2.png" null: 2>&1 || true; } | grep -o '^[0-9]*' || echo 99999) < 60)); }

made_for_tests() { ("$bin/launcher-ui" --sample 2>&1 || true) | grep -q 'needs a value'; }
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
  printf '[Desktop Entry]\nType=Application\nName=Zebra test\nExec=sh -c "echo started >> %s/started"\n' "$shots" > "$XDG_DATA_HOME/applications/zebra.desktop"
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
