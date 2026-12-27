#!/usr/bin/env bash
# Do pages work? Drives the made-up ones of sample/pages.rs with real keys in a throwaway compositor and says ok or FAIL for each point.
#   crates/ui/pages.sh [folder for screenshots [part...]]      after `tools/build`
# Without a part all of them run, one after the other. Each has a compositor of its own and needs nothing from the others.
# UI_BIN: a folder with other programs to test.
set -euo pipefail
self=$(readlink -f "${BASH_SOURCE[0]}") root=$(cd "$(dirname "$self")/../.." && pwd)
: "${TMPDIR:=/tmp}"; export bin=${UI_BIN:-$root/drops/build}; [[ -d $bin/bin ]] && bin=$bin/bin
parts=(question late todo held form secret screen charts pictures load shaders themes glass wallpaper outside unknown status codes strangers letters search tabs sight next buttons back rows)
limit=70 # Seconds for one part.

question() {
  # Typing on must never say yes to a plugin.
  start permissions; wtype 'page permissions'; sleep 0.2
  wtype -k Return -k Return -k Down -k Return -k space -k Tab -k Return; sleep 0.2
  say "keys typed on do nothing to a question" not told Submit
  start question; page permissions; wtype -k Return -k space -k Return; sleep 0.3; shot permissions
  say "Enter alone doesn't agree" not told
  wtype -k Down -k space -k Down -k Return; sleep 0.3; shot permissions-folder
  say "Enter in a field of the question only goes on" not told Submit
  sleep 0.6; wtype -k Return; sleep 0.3 # "Allow" takes a pause before it.
  say "Allow agrees, with what was chosen" told 'Submit .*"files": String("/home"), "net": Bool(false)'
  wtype -k Escape; sleep 0.3
  say "Esc closes the page, and says so once" test "$(grep -c '^page Closed' "$log")" = 1
  shot closed; say "and the window stays" mapped

  # The same while the window opens: what is typed early waits for it.
  wtype 'later page permissions'; sleep 0.2; wtype -k Return; await 3 not mapped
  for i in $(seq 25); do wtype -k Return -k Tab -k space; sleep 0.05; done; await 3 mapped; sleep 0.3
  say "nor while the window opens with a question" test "$(grep -c '^page Submit' "$log")" = 1
  wtype -k Tab; sleep 0.7; click 505 545; sleep 0.3; shot permissions-click
  say "a click on Allow agrees" test "$(grep -c '^page Submit' "$log")" = 2
}
late() {
  # A page that comes late leaves the keyboard to the prompt.
  start late; wtype 'slow page todo'; sleep 0.2; wtype -k Return; sleep 0.3; wtype '$ an'; sleep 2; shot late
  wtype oth; sleep 0.2; say "what is typed when a page comes doesn't go to the page" not told
  wtype -M ctrl -k o -m ctrl; sleep 0.2; shot late-taken; wtype -k Down; wtype n; sleep 0.2; say "Ctrl O takes the page" told 'Key("n")'
  wtype -k Escape; sleep 0.3; wtype er; sleep 0.2; wtype -k Return; sleep 0.4
  say "and the line is whole when the page is closed" grep -qx 'ran \$ another' "$log"
  start late-alone; wtype 'slow page todo'; sleep 0.2; wtype -k Return; sleep 2.3; shot late-alone
  wtype n; sleep 0.2; say "a late page doesn't take the first letter either" not told; wtype -k BackSpace; sleep 0.2
  click 906 440; sleep 0.3; say "a click takes it, and does nothing else" not told; shot late-clicked # On a button.
  wtype -k Down; wtype n; sleep 0.2; say "then it gets the keys" told 'Key("n")'
  start late-escape; wtype 'slow page todo'; sleep 0.2; wtype -k Return; sleep 2.3; wtype -k Escape; sleep 0.3
  say "Esc closes a late page" told Closed; say "but not the window" mapped
  wtype 'slow page todo'; sleep 0.2; wtype -k Return; sleep 2.3; wtype '$ x'; sleep 0.2; wtype -k Return; sleep 0.4; shot late-log
  start behind; wtype 'slow page todo'; sleep 0.2; wtype -k Return; sleep 0.2; page form; wtype ' Lovelace'; sleep 1.5; shot behind
  wtype ' too'; sleep 0.6; say "it doesn't take another page away" told 'String("Ada Lovelace too")'
  wtype -k Escape; sleep 0.4; shot behind-comes; wtype -k Tab; sleep 0.3; wtype -k Down; wtype n; sleep 0.2
  say "but comes when that one is closed" told 'Key("n")'

  # It comes right after another Enter or key, which was for something else.
  start other; wtype 'slow page todo'; sleep 0.2; wtype -k Return; sleep 0.8; wtype '$ x'; sleep 0.1; wtype -k Return; sleep 0.8; shot other
  wtype '$ another'; sleep 0.2; wtype -k Return; sleep 0.4
  say "a page doesn't pass for the answer to another line" grep -qx 'ran \$ another' "$log"
  start press; wtype 'slow page todo'; sleep 0.2; wtype -k Return; sleep 0.1
  wtype 'page game'; sleep 0.1; wtype -k Return; sleep 0.4; wtype -k space; sleep 1.2; shot press
  wtype -k space; sleep 0.2; say "nor for the answer to a key on another page" test "$(grep -c 'Key("space")' "$log")" = 2
  # One that opens and closes again and again gets the keyboard once. Each time it is there for 0.15 s.
  start again; wtype 'again page todo'; sleep 0.2; wtype -k Return; sleep 0.25
  for c in '$' ' ' a n o t h e r; do wtype -- "$c"; sleep 0.1; done; sleep 0.7; wtype -k Return; sleep 0.4
  say "a page that comes again and again takes no letters" grep -qx 'ran \$ another' "$log"
  start twice; wtype 'slow page todo'; sleep 0.2; wtype -k Return; sleep 2.3; page todo; wtype -k Down; wtype n; sleep 0.2
  say "asked for again, an open page gets the keys" told 'Key("n")'
}
todo() {
  start todo; page todo; shot todo
  wtype dent; sleep 0.3; shot todo-search
  wtype -k Return; sleep 0.2; say "Enter in the search takes the first one" told 'Row { card: "tasks", row: "call", button: None }'
  wtype -k BackSpace -k BackSpace -k BackSpace -k BackSpace; sleep 0.1
  wtype -k Down -k space; sleep 0.2; say "space ticks a row" told 'Check { card: "tasks", row: "milk", on: true }'; shot todo-ticked
  wtype -k Down -k Right -k Return; sleep 0.2; say "a button of a row" told 'Row { card: "tasks", row: "call", button: Some("remove") }'
  wtype n; sleep 0.2; say "a key of the page" told 'Key("n")'
  wtype -k Tab; wtype Eggs; sleep 0.6; say "typed text is reported after a moment" told 'Change { card: "add", field: "new", value: String("Eggs") }'
  wtype ' and'; wtype -k Return; sleep 0.4; shot todo-added
  say "Enter sends the form, after the change" test "$(grep -E '^page (Change|Submit)' "$log" | tail -2 | grep -oE 'Change|Submit|"Eggs and"' | paste -sd' ')" = 'Change "Eggs and" Submit "Eggs and"'
  wtype Bread; sleep 0.5; say "then the field is empty, with the focus" told 'value: String("Bread")'
  wtype -M ctrl -k Tab -m ctrl; sleep 0.3; say "Ctrl Tab" told 'Tab(1)'; shot todo-tab
  wtype -k Tab -k Tab -k Return; sleep 0.2; say "the button of the page" told 'Button("clear")'
  say "it can hide the window" until_yes 2 not mapped; await 3 mapped; sleep 0.4; shot todo-again
  wtype -M shift -k Tab -k Tab -m shift; wtype s; sleep 0.5; say "the page is still there, and so is what was typed" told 'String("Breads")'
  click 471 431; sleep 0.2; say "a click ticks a row" told 'Check { card: "tasks", row: "call", on: true }'
  click 906 374; sleep 0.2; say "a click on a button of a row" told 'Row { card: "tasks", row: "milk", button: Some("remove") }'
  click 1432 191; sleep 0.3; say "a click on a tab" told 'Tab(2)'
}
held() {
  # A key held down comes again and again. On a button that would delete one row after the other.
  local hold='-P space -s 1500 -p space' remove='Row { card: "tasks", row: "call", button: Some("remove") }'
  start held; page todo; wtype -k Down -k Down -k Right; sleep 0.2; wtype $hold; sleep 0.3
  say "space held down on a button of a row presses it once" times 1 "$remove"
  wtype -k space; sleep 0.1; wtype -k space; sleep 0.3; say "pressed two more times, two more" times 3 "$remove"
  wtype -P Return -s 1500 -p Return; sleep 0.3; say "Enter held down counts once too" times 4 "$remove"
  wtype -k Tab; wtype Eggs; wtype $hold; wtype and; sleep 0.6; shot held-typed
  say "in a field it goes on typing" told 'String("Eggs   *and")'
  wtype -M shift -k Tab -m shift; wtype -k Down -k Down -k Right; sleep 0.2; wtype $hold; sleep 0.3
  say "and after that it presses once again" times 5 'Row { card: "tasks", '
  start held-game; page game; wtype $hold; sleep 0.3; say "a key of the page comes once too" times 1 'Key("space")'
  start held-screen; page screen; wtype $hold; sleep 0.3; say "but a page that gets every key gets all of them" more 3 space
  start held-late; wtype 'slow page todo'; sleep 0.2; wtype -k Return; sleep 2.3; wtype '$ a'; wtype $hold; wtype b; wtype -k Return; sleep 0.4
  say "and the prompt too, while a page waits below it" grep -qx 'ran \$ a   *b' "$log"
  # The key that opened a page is still down.
  start held-opens; wtype 'page form'; sleep 0.2; wtype -P Return -s 1500 -p Return; sleep 0.3; say "the Enter that opened a form doesn't send it" not told Submit
  wtype -k Escape; sleep 0.3; wtype 'page permissions'; sleep 0.2; wtype -P Return -s 2500 -p Return; sleep 0.3; wtype $hold; sleep 0.3
  say "nor agrees to a question, and neither does space" not told Submit
}
form() {
  start form; page form; shot form
  wtype -k Tab -k Down; wtype -k Down; wtype -k Tab -k Right; sleep 0.2
  say "right in a choice" told 'field: "size", value: String("Large")'; shot form-choice
  wtype -k Tab -k Left -k Left -k Left -k Tab -k Right -k Prior -k Tab -k Left; sleep 0.3; shot form-slider
  say "a long choice, a date and a slider" told 'String("Time zone number 30")' 'String("2026-12-25")' 'Number(0.35)'
  click 501 554; click 484 654; click 766 754; click 1206 846; sleep 0.3; shot form-clicks
  say "the same with clicks" told 'String("Small")' 'String("Time zone number 29")' 'String("2026-11-26")' 'Number(0.75)'
  # What Tab brings into view is pressed only when it has been on the screen.
  wtype -k Tab; sleep 0.2; wtype -k space -k Tab; sleep 0.2; wtype -k Return; sleep 1.5; shot form-end; say "without dialogs for files the page stays" mapped
  for i in 1 2 3; do wtype -k Return; sleep 0.4; done; say "however often one asks" mapped
  wtype /tmp/x; wtype -k Return; sleep 0.3
  say "all values" told 'Submit .*"loud": Bool(true), "name": String("Ada"), .*"photo": String("/tmp/x")'
  wtype -k Escape; sleep 0.3; wtype fi; sleep 0.3; shot after; say "typing goes to the prompt again" mapped
}
status() {
  start status; wtype '$ status 5'; sleep 0.2; wtype -k Return; sleep 0.5; shot status
  wtype -k Down; sleep 0.2; shot status-chosen; wtype -k Return; sleep 0.4
  say "Enter on a line above the log does what it is for" test "$(grep -cx 'ran \$ mail' "$log")" = 1
  wtype -k Down -k Down -k Down; sleep 0.2; shot status-log;
  wtype -k Up; sleep 0.2; wtype -k Return; sleep 0.4; say "and Up leads back" test "$(grep -cx 'ran \$ updates' "$log")" = 1
  click 560 470; sleep 0.3; shot status-all
  wtype fi; sleep 0.3; shot status-typed; wtype -k Escape; wtype '$ status 0'; sleep 0.2; wtype -k Return; sleep 0.4; shot status-none
}
codes() {
  start codes; page codes; shot codes
  wtype -k Down -k Return; sleep 0.2; say "Enter on a row with a value" told 'Row { card: "codes", row: "mail", button: None }'
  wtype -k Down -k Right -k Return; sleep 0.2; say "and on its button" told 'Row { card: "codes", row: "forge", button: Some("copy") }'
}
strangers() {
  # The text of a notification never gets into the prompt.
  start strangers; wtype '$ notify'; sleep 0.2; wtype -k Return; sleep 0.5; wtype -k Down; sleep 0.2; shot strangers
  wtype -k Return; sleep 0.3; shot strangers-enter; click 640 387; click 560 446; sleep 0.3; shot strangers-click; wtype -k Return; sleep 0.3
  wtype -k Escape; sleep 0.1; wtype '$ x'; sleep 0.2; wtype -k Return; sleep 0.4
  say "nothing of a notification gets into the prompt" test "$(grep '^ran' "$log" | paste -sd'|')" = 'ran $ notify|ran $ x'
}
tabs() {
  # Nine of them don't fit beside the title.
  start tabs; page tabs; shot tabs; wtype -M ctrl -M shift -k Tab -m shift -m ctrl; sleep 0.4; shot tabs-last
  wtype -M ctrl -k Tab -m ctrl; sleep 0.4; shot tabs-first; say "back at the first one, it is where it was" tabbar tabs tabs-first
  click 921 191; sleep 0.4; shot tabs-second; say "a click on the second one" told 'Tab(1)'
  wtype -k Down -k Down -k space; sleep 0.3; shot tabs-switch; say "space switches a row" told 'Check { card: "commands", row: "bluetooth", on: true }'
  wtype -k Down -k space; sleep 0.2; say "one that is a tick too is a switch" told 'Check { card: "commands", row: "both", on: false }'
  start tabs-title; page title; shot tabs-title; click 1319 191; click 1415 191; sleep 0.3; say "a long title leaves the tabs their room" told 'Tab(1)' 'Tab(2)'
}
sight() {
  # A page opens at its beginning, and Enter and space press only what can be seen, whatever has moved it away.
  local i row='Row { card: "born", row: "r0", button: None }'
  start sight; page events; shot sight; wtype -k Return -k space -k Return; sleep 0.3
  say "nothing far below is pressed when a page opens" not told
  wheel -999; shot sight-top; say "it opens at its beginning" bar sight sight-top
  wtype -k Tab; sleep 0.2; shot sight-tab; say "Tab leads to the search far below" not bar sight sight-tab
  wtype -k Down -k Return; sleep 0.2; say "what has the focus is pressed when it can be seen" times 1 "$row"
  wheel -999; wtype -k Return; sleep 0.2; shot sight-shown; say "Enter doesn't press what was scrolled away" times 1 "$row"
  say "but shows it" not bar sight sight-shown
  wtype -k Return; sleep 0.2; say "and then presses it" times 2 "$row"
  wheel -999; wtype -k space; sleep 0.2; wheel -999; wtype -k Return; sleep 0.2; say "nor does a space" times 2 "$row"
  for i in 1 2 3; do wtype -k Prior; done; sleep 0.2; wtype -k Return; sleep 0.2; say "nor after Page Up" times 2 "$row"
  wtype g; sleep 0.5; shot sight-news; wtype -k Return; sleep 0.2; say "nor when a card above it has grown" times 2 "$row"
  wtype -k Return; sleep 0.2; say "but the second time" times 3 "$row"
  wlr-randr --output HEADLESS-1 --custom-mode 1920x620; sleep 0.8; shot sight-small; wtype -k Return; sleep 0.3; wtype -k Return; sleep 0.3
  say "in a window that got smaller it can be brought into view too" test "$(grep -cF "$row" "$log")" -gt 3
  wlr-randr --output HEADLESS-1 --custom-mode 1920x1080; sleep 0.8
  wtype -k Up; wtype x; sleep 0.3; wheel -999; shot sight-away; wtype y; sleep 0.4; shot sight-typed; say "typing shows the field" not bar sight-away sight-typed

  start sight-asks; page asks; sleep 0.5; shot sight-asks; wtype -k Tab; wtype -k Tab; sleep 0.2; wheel -999
  sleep 0.7; wtype -k Return; sleep 0.8; say "Allow isn't pressed while nobody can see it" not told Submit
  wtype -k Return; sleep 0.2; shot sight-allow; say "but when it is there" told Submit
  # The buttons below the page are always there: they move nothing.
  start sight-bar; page events; shot sight-bar; wtype -M shift -k Tab -m shift; sleep 0.3; shot sight-bar-focus
  say "a button below the page doesn't scroll it" bar sight-bar sight-bar-focus
}
next() {
  # The next part of a page begins at its beginning. News leaves it where it is.
  start next; page events; shot next; wheel 999; wtype -M shift -k Tab -m shift; sleep 0.2; shot next-end; wtype -k Return; sleep 0.6; shot next-part
  say "a button for the next part" told 'Button("next")'; say "shows it from its beginning" bar next next-part
  wtype -k Return; sleep 0.3; say "and nothing out of sight is pressed there" not told 'Row|previous'
  wheel 300; shot next-wheel; wtype g; sleep 0.5; shot next-news
  say "news doesn't scroll it to the beginning" not bar next next-news
}
buttons() {
  # In the page, below what they belong to. And far too many of them.
  local i
  start buttons; page many; shot buttons; wtype -k Right -k Right -k Return; sleep 0.3; shot buttons-right
  say "the arrows lead along the buttons in a page" told 'Button("Choice3")'
  wtype -k Down; wtype -k Return; sleep 0.2; say "and down to what comes below them" told 'Row { card: "rows", row: "r1", button: None }'
  click 532 303; sleep 0.3; say "a click on one" told 'Button("Choice1")'
  wtype -M shift -k Tab -m shift; sleep 0.2; for i in $(seq 38); do wtype -k Right; done; sleep 0.3; shot buttons-below
  wtype -k Return; sleep 0.2; say "far too many below the page scroll by themselves" told 'Button("Button39")'
  first() { magick "$shots/$1.png" -crop 300x28+460+250 +repage rgb:-; } # the line that the page begins with
  say "and leave the page where it is" cmp -s <(first buttons) <(first buttons-below)
}
back() {
  # Escape goes one step back, and the second one in a row always to the prompt.
  start back; page shelf; shot back; wtype -k Down -k Down -k Right; sleep 0.2; shot back-focus; wtype -k Return; sleep 0.6; shot back-form
  say "a button of a row opens a form" told 'button: Some("rename")'
  wtype -k Escape; sleep 0.6; shot back-again; say "Esc presses the button that leads back" told 'Back("cancel")'; say "and closes nothing" not told Closed
  wtype -k Return; sleep 0.6; say "the focus is where it was" times 2 'row: "Tools", button: Some("rename")'
  wtype -M ctrl -k a -m ctrl; wtype Hammers; wtype -k Return; sleep 0.6; shot back-renamed; wtype -k Return; sleep 0.3
  say "after a new name it is on the row with that name" told 'Row { card: "rows", row: "Hammers", button: None }'
  wtype -k Tab; wtype -k Return; sleep 0.6; shot back-question; wtype -k Escape; sleep 0.6; shot back-asked; wtype -k Return; sleep 0.6
  say "from a question too" times 2 'Button("delete")'; wtype -k Escape; sleep 0.6; wtype -k Up; say "which nobody answers with Esc" times 0 'Button("yes")'
  wtype -k Escape; sleep 0.6; wtype -k Escape; sleep 0.4; say "from the first page Esc leads to the prompt" told 'Back("home")' Closed
  start back-stuck; page stuck; wtype -k Escape; sleep 0.4; shot back-stuck; say "a plugin that doesn't answer" not told Closed
  wtype -k Escape; sleep 0.4; say "can't hold the user" told Closed; shot back-prompt; say "who is back at the prompt" mapped
  start back-loop; page loop; wtype -k Escape; sleep 0.5; wtype -k Escape; sleep 0.4; say "nor one that always shows one more page" told Closed
  start back-arrow; page stuck; click 473 191; sleep 0.4; say "the arrow at the top does the same" told 'Back("home")'; say "at first" not told Closed
  click 473 191; sleep 0.4; say "and leads to the prompt then" told Closed
}
rows() {
  # All buttons of a row can be reached, however many there are, and nothing is pressed that can't be seen.
  local kind i all
  for kind in wide "wide long"; do
    start "rows-${kind#* }"; page "$kind"; shot "rows-${kind#* }"; wtype -k Down; all=()
    for i in {1..20}; do all+=("row: \"job2\", button: Some(\"b$i\")"); wtype -k Right; sleep 0.12; wtype -k Return; sleep 0.12; done
    shot "rows-${kind#* }-last"; say "$kind: each of 20 long buttons is pressed when it can be seen" told "${all[@]}"
    wtype -k Down -k Right -k Return; sleep 0.3; say "$kind: and the row below it" told 'row: "job3", button: Some("remove")'
  done
  # What the user does to a row leads to the next one. What goes by itself never brings the focus to a button.
  start rows-timers; page timers; wtype $(printf -- '-k Down %.0s' {1..40}) -k Right; sleep 0.3; shot rows-timers; wtype -k Return; sleep 0.6; shot rows-timers-removed
  say "the row is removed" told 'row: "job41", button: Some("remove")'; say "and the list stays where it is" bar rows-timers rows-timers-removed
  wtype -k Return; sleep 0.3; say "with the focus on the same button of the next row" told 'row: "job42", button: Some("remove")'
  start rows-news; page news; wtype -k Down -k Down -k Right; sleep 0.3; shot rows-news; until_yes 5 grep -qx news "$log"; wtype -k Return; wtype -k space; sleep 0.2; shot rows-news-gone
  say "a row that goes by itself: Enter does nothing right after it" not told Row; sleep 0.6; wtype -k Return; sleep 0.2
  say "and then means the row in its place, not its button" told 'row: "job4", button: None'
}
search() {
  local l
  start search; for l in everything one 'parcel has come' two; do wtype "\$ $l"; sleep 0.2; wtype -k Return; sleep 0.4; done
  wtype /PARCEL; sleep 0.5; shot search; wtype -k Return; sleep 0.2; shot search-chosen
  say "Enter in a search runs nothing" test "$(grep -c '^ran' "$log")" = 4
  wtype -k Return; sleep 0.3; wtype -k Return; sleep 0.4
  say "it chooses what was found, and the second one takes it" test "$(grep -cx 'ran $ parcel has come' "$log")" = 2
  wtype '/umbrella it'; sleep 0.5; shot search-output; wtype ' nowhere'; sleep 0.5; shot search-nothing; wtype -k Escape; sleep 0.3; shot search-over
  wtype '/@to'; sleep 0.5; shot search-names; wtype -k Return; sleep 0.5; shot search-today; wtype -k Escape
  wtype 'log only commands'; sleep 0.3; wtype -k Return; sleep 0.5; shot search-only
  wtype '$ notify'; sleep 0.3; wtype -k Return; sleep 0.5; shot search-hides; wtype -k Escape; sleep 0.3; shot search-whole
  say "Esc leaves the filter first, and not the window" mapped
}
letters() {
  local size
  for size in 0.8 1.5; do
    start "letters-$size"; wtype '$ everything'; sleep 0.2; wtype -k Return; sleep 0.5
    wtype "\$ letters $size"; sleep 0.2; wtype -k Return; sleep 0.8; shot "letters-$size"
    touch "$shots/files/toggle"; await 3 not mapped; touch "$shots/files/toggle"; await 3 mapped; sleep 0.4; shot "letters-$size-again"
    wtype o; sleep 0.4; shot "letters-$size-list"; wtype -k Escape
    for p in form charts pictures screen codes; do page $p; shot "letters-$size-$p"; wtype -k Escape; sleep 0.3; done
  done
  start letters-other; wtype '$ letters 1 freeserif'; sleep 0.2; wtype -k Return; sleep 0.8; shot letters-other
  say "a font of the system is found, whatever its capitals" not grep -q 'there is no font' "$log"
  for i in 1 2; do wtype '$ letters 1.1 Nonsense'; sleep 0.2; wtype -k Return; sleep 0.3; wtype '$ letters 1'; sleep 0.2; wtype -k Return; sleep 0.3; done
  say "one that isn't there is named once" test "$(grep -c 'there is no font “Nonsense”' "$log")" = 1
}
secret() {
  # Not in the page's log, not in the clipboard, and only once in what is sent.
  start secret; page secret; shot secret; wtype -k Tab; sleep 0.1; wtype 'xyzzy1'; sleep 0.6; shot secret-typed
  say "what is typed into a field for a secret isn't reported" not told Change
  printf 'before' | wl-copy; wtype -M ctrl a c x -m ctrl; sleep 0.2
  say "nor copied or cut" test "$(wl-paste -n)" = before
  wtype -k Return; sleep 0.4; shot secret-sent
  say "Enter sends it, and nothing for the one that was left alone" told 'Submit .*"key": String("xyzzy1"), "name": String("Ada"), "other": Null'
  wtype -M ctrl z -m ctrl; sleep 0.2; wtype -k Return; sleep 0.4
  say "then the field is empty, also after undo" test "$(grep -c '"key": Null' "$log")" = 1
  wtype half; sleep 0.2; touch "$shots/files/toggle"; await 3 not mapped; touch "$shots/files/toggle"; await 3 mapped; sleep 0.4; shot secret-again
  wtype -k Tab; wtype -k Return; sleep 0.4; say "and a window that was hidden has forgotten it" test "$(grep -c '"key": Null' "$log")" = 2
  say "it is in no other line" test "$(grep -c xyzzy1 "$log")" = 1
  # What the window tells the input method, on the wire.
  listens() { grep -oE 'zwp_text_input_v3[@#][0-9]+\.(enable|disable)' "$log" | tail -1 | cut -d. -f2; }
  local a b c; wire=1 start secret-wire; page secret; a=$(listens); wtype -k Tab; sleep 0.3; b=$(listens); wtype -M shift -k Tab -m shift; sleep 0.3; c=$(listens)
  if [[ -z $a ]]; then echo "  skipped  input methods: this compositor has none"
  else say "an input method hears nothing of it ($a, $b, $c)" test "$a $b $c" = "enable disable enable"; fi
}
screen() {
  start screen; page screen; shot screen
  wtype aA? -k Tab -k Return -k Up -k space -k F5 -k BackSpace; wtype -M ctrl b -m ctrl; wtype -M shift -k Left -m shift; sleep 0.3
  say "a page that wants them gets all keys" test "$(grep -oP '^page Key\("\K[^"]*' "$log" | paste -sd' ')" = 'a A ? tab enter up space f5 backspace ctrl-b shift-left'
  click 961 541; sleep 0.2; say "a click is the number of a cell" told 'Select { card: "screen", index: [0-9]+ }'; grep '^page Select' "$log" || true
  wtype -k Escape; sleep 0.3; say "Esc closes it" told Closed
  start screen-busy; page "busy screen"; sleep 0.5; shot screen-busy
  local used; used=$(cpu 4); say "thirty new screens a second need $((used / 40)) % of a processor" test "$used" -lt 1200
  # The same characters come back every 0.27 s, and the time since the first picture is close to a multiple of that: one more isn't enough.
  moves() { shot screen-later; not cmp -s "$shots/screen-busy.png" "$shots/screen-later.png"; }; say "and it moves" until_yes 2 moves
}
charts() {
  start charts; page charts; shot charts
  wtype -k Right -k Right; sleep 0.2; say "right in a chart" told 'Select { card: "rain", index: 5 }'; shot charts-selected
  click 879 447; sleep 0.2; say "a click in a chart" told 'Select { card: "rain", index: 10 }'
  click 1002 409; sleep 0.2; shot charts-line; click 1312 299; sleep 0.2; shot charts-clicked; click 879 447
  wtype -k Tab -k Tab -k Tab -k Right -k Return; sleep 0.3; shot charts-sorted
  wtype -k Down; for i in $(seq 14); do wtype -k Down; done; sleep 0.3; shot charts-table
}
pictures() {
  start pictures; page pictures; sleep 1; shot pictures
  wtype -k Right; sleep 0.2; say "the next picture" told 'Select { card: "walls", index: 3 }'
  wtype -k Return; sleep 0.2; say "Enter chooses it" told 'Row { card: "walls", row: "t3", button: None }'
  click 510 290; sleep 0.2; say "a click takes one" told 'Select { card: "walls", index: 0 }'
  click 510 290; sleep 0.2; say "and another click chooses it" told 'Row { card: "walls", row: "t0", button: None }'
  wtype -k Next -k Next; sleep 0.3; shot pictures-end
  click 473 191; sleep 0.2; say "the arrow at the top closes the page" told Closed
}
# Pages that could be a lot of work.
load() {
  start busy; page "busy pictures"; shot busy
  wheel 999; shot busy-wheel; sleep 0.7; shot busy-later
  say "the wheel scrolls while a page is sent again and again" not bar busy busy-wheel
  say "which doesn't take it back" bar busy-wheel busy-later
  wtype -k Right; sleep 0.3; shot busy-key; say "but a key does" not bar busy-later busy-key
  start long; page long; sleep 0.5; shot long; wtype n; say "far too much text doesn't hold up the window" until_yes 1 told 'Key("n")'
  start boxes; page boxes; sleep 0.5; shot boxes; wtype n; say "nor does text that no font here has" until_yes 3 told 'Key("n")'
  start waves; page waves; sleep 0.5; shot waves
  local took; took=$(for i in 1 2 3; do wtype -k Down; answer n; done | sort -n | head -1)
  say "nor do far too many charts: a key takes $took ms" test "$took" -lt 250
  start game; page game; shot game
  wtype -k space; sleep 0.2; say "a game gets its keys" told 'Key("space")'
  say "and needs no processor time while nothing changes: $(cpu 2) ms in 2 s" test "$(cpu 2)" -lt 5
}
shaders() {
  start shaders; page shaders; sleep 2; shot shaders1; sleep 0.5; shot shaders2
  say "a shader moves" not cmp -s "$shots/shaders1.png" "$shots/shaders2.png"
  preview() { pgrep -P $pid -f 'launcher-wallpaper preview'; }
  say "it has a process of its own" preview
  wtype -k Escape; sleep 0.5; say "which ends with the page" not preview
}
themes() {
  for theme in gruvbox-light nord rose-pine; do
    export SAMPLE_THEME=$theme
    start $theme; page permissions; sleep 0.5; wtype -k Tab; sleep 0.2; shot permissions-$theme
  done
  export SAMPLE_THEME=gruvbox-light
  for p in todo form charts pictures; do start $p-light; page $p; shot $p-light; done
}
glass() {
  # A window as clear as glass, and behind it one in the colour of the text: a question can be read all the same.
  export SAMPLE_GLASS=1
  swaybg -c '#ebdbb2' >/dev/null 2>&1 & sleep 0.5
  start glass; page todo; shot glass-page; wtype -k Escape; sleep 0.3; page permissions; shot glass-question
  bright() { magick "$shots/$1.png" -crop 1x1+1200+700 +repage -format '%[fx:luminance]' info:; } # where there is nothing but the background
  say "a page is as clear as that: $(bright glass-page)" awk -v a="$(bright glass-page)" 'BEGIN { exit !(a > 0.6) }'
  say "but not the question: $(bright glass-question)" awk -v a="$(bright glass-question)" 'BEGIN { exit !(a < 0.3) }'
}
wallpaper() {
  # Our own page about the wallpaper, in the real program.
  export XDG_DATA_DIRS="$shots/none"
  "$bin/launcher-ui" --seconds 30 --show > "$shots/real.log" 2>&1 & pid=$!; await 10 mapped; sleep 0.5
  wtype wallpaper; sleep 0.4; wtype -k Return; sleep 1; wheel 999; shot wallpaper-wheel; sleep 1.5; shot wallpaper-later
  wheel -999; sleep 1.5; shot wallpaper
  say "the wheel scrolls while the small pictures come" not bar wallpaper wallpaper-wheel
  say "which don't take it back either" bar wallpaper-wheel wallpaper-later
  wtype -k Right; sleep 1.5; shot wallpaper-next; wtype -k Tab; sleep 0.3; wtype -k Right -k Right; sleep 1; shot wallpaper-slider
  wtype -k Escape; sleep 0.3; wtype wallpaper; sleep 0.4; wtype -k Return; sleep 1; "$bin/launcher" show zebra; sleep 0.5; shot wallpaper-prompt
  "$bin/launcher" quit
}

inside() {
  part=$1
  umbriel msg cheatsheet-close >/dev/null 2>&1 || true
  "$root/tools/look-10" "$bin"
  # The seat needs a keyboard that stays: without one the window loses the focus after every wtype, and hides.
  wtype -s $((limit * 1000)) & sleep 0.2
  swaybg -c '#5a7a6a' >/dev/null 2>&1 & sleep 0.3
  memory & local watch=$!
  "$part"
  stop; kill $watch
  echo "the end"
}

# Five times a second: the name, the most that one process has used until now, and what all of that name use at the moment. In KB, and what
# processes share counts for each. The last growth of one that ends within that time can be missed.
memory() {
  while sleep 0.2 && [[ -d /proc/$$ ]]; do
    ours | sed 's|.*|/proc/&/status|' | xargs -r awk '
      /^Name:/ { n = $2 } /^VmHWM:/ && $2 > most[n] { most[n] = $2 } /^VmRSS:/ { all[n] += $2 }
      END { for (n in most) print n, most[n], all[n] }' 2>/dev/null || true
  done > "$shots/memory-$part"
}
# Our programs below this script, and no other launcher on this computer.
ours() {
  ps -eo pid=,ppid=,comm= | awk -v me=$$ '
    { up[$1] = $2; name[$1] = $3 }
    END { for (p in name) if (name[p] ~ /^launcher/) { for (q = p; q in up && q != me; q = up[q]); if (q == me) print p } }'
}

start() {
  stop
  log="$shots/$1.log"; WAYLAND_DEBUG=${wire:-0} "$bin/launcher-ui" --seconds 40 --show --sample "$shots/files" > "$log" 2>&1 & pid=$!
  await 10 mapped; sleep 0.5
}
stop() { if [[ -n ${pid:-} ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi; }
page() { wtype "page $1"; sleep 0.2; wtype -k Return; sleep 0.7; }
click() { wlrctl pointer move -9999 -9999; wlrctl pointer move $(($1 * 4 / 5)) $(($2 * 4 / 5)); wlrctl pointer click left; } # a pixel of the screenshot
wheel() { wlrctl pointer move -9999 -9999; wlrctl pointer move 768 400; wlrctl pointer scroll "$1" 0; sleep 0.3; }
bar() { cmp -s <(edge "$1") <(edge "$2"); } # Is the scroll bar of both screenshots at the same place?
edge() { magick "$shots/$1.png" -crop 8x600+1474+250 +repage rgb:-; }
outside() {
  # Lines from outside, in the real program: a key of the compositor may open a page and write in it, a status bar may not.
  export XDG_DATA_DIRS="$shots/none"
  real() { stop; "$bin/launcher-ui" --seconds 40 "$@" >> "$shots/outside.log" 2>&1 & pid=$!; }
  open() { real --show; await 10 mapped; sleep 0.5; }
  run() { "$bin/launcher" run "$@" wallpaper > /dev/null 2>&1 || true; }
  begin() { : > "$shots/typed"; wtype '$ echo one'; }
  finish() { wtype " two > '$shots/typed'"; sleep 0.3; wtype -k Return; sleep 0.6; } # The whole line has gone to the prompt, or it is lost.
  whole() { say "$1" grep -qx 'one two' "$shots/typed"; }
  open; begin; sleep 1; finish; whole "a line that nothing disturbs runs"
  wtype wallpaper; sleep 0.4; wtype -k Return; sleep 1; shot outside-page
  open; begin; sleep 1; run; sleep 0.8; finish; whole "a line from outside takes nothing from somebody who stops for a moment"
  open; begin; sleep 0.3; run --show; sleep 0.8; finish; whole "nor one with --show while there is text"
  open; run --show; sleep 0.8; begin; finish; whole "or while the prompt is empty"

  hidden() { real; sleep 2; }
  hidden; (for i in 1 2 3 4 5 6 7 8; do run; sleep 0.3; done) & bar=$!; sleep 1; "$bin/launcher" toggle; await 3 mapped; begin; sleep 0.8; finish; wait $bar
  whole "nor one that comes again and again, from before the window was open"
  hidden; "$bin/launcher" toggle; run --show; await 3 mapped; sleep 0.8; begin; finish; whole "nor --show right after the user has opened the window"
  hidden; run --show; await 3 mapped; sleep 1; shot outside-run
  say "but with the window hidden, --show opens it with the page, which has the keyboard" top outside-page outside-run

  # Nothing is running. Who starts the launcher this way is gone at once, so it isn't ours to stop: it ends with `quit`, or with the compositor.
  stop; pid=; run; sleep 0.5; say "without --show a line starts nothing" not "$bin/launcher" status
  local from; from=$(date +%s%N); run --show; await 3 mapped; from=$((($(date +%s%N) - from) / 1000000)); sleep 1; shot outside-start
  say "with it the launcher starts, and the page has the keyboard too: open after $from ms" top outside-page outside-start
  "$bin/launcher" quit
  from=$(date +%s%N); "$bin/launcher" toggle; await 3 mapped; echo "        (toggle starts it in $((($(date +%s%N) - from) / 1000000)) ms)"; "$bin/launcher" quit
}

unknown() {
  # A line that nobody knows may be a password for another window: it can be corrected as long as the launcher runs, and is in none of its files.
  export XDG_DATA_DIRS="$shots/none"
  real() { "$bin/launcher-ui" --seconds 40 --show >> "$shots/unknown.log" 2>&1 & pid=$!; await 10 mapped; sleep 0.5; }
  : > "$shots/unknown.log"; rm -f "${shots:?}/corrected"
  real; shot unknown-before; wtype "xyzzy\$ echo right > '$shots/corrected'"; sleep 0.3; wtype -k Return; sleep 0.6; shot unknown-said
  "$bin/launcher" run 'plover xyzzy' >/dev/null 2>&1 || true; sleep 0.3
  "$bin/launcher" hide; await 3 not mapped; "$bin/launcher" show; await 3 mapped; sleep 0.6; shot unknown-still
  say "the log still has it when the window comes back" not body unknown-before unknown-still
  wtype -k Up; sleep 0.3; shot unknown-up; wtype -k Home -k Delete -k Delete -k Delete -k Delete -k Delete; sleep 0.3; shot unknown-corrected; wtype -k Return; sleep 0.6
  say "the arrow key brings it back, to correct it" grep -qx right "$shots/corrected"
  files() { grep -rlae "$1" "$HOME" "$shots/unknown.log"; }
  say "the corrected line is saved" until_yes 3 files 'echo right'
  say "and nothing of the other one, while it runs" not files xyzzy
  "$bin/launcher" quit; wait $pid 2>/dev/null || true
  say "nor when it has ended" not files xyzzy
  real; shot unknown-after; wtype -k Up; sleep 0.3; shot unknown-after-up
  "$bin/launcher" quit; wait $pid 2>/dev/null || true
}

tabbar() { cmp -s <(magick "$shots/$1.png" -crop 1048x64+436+154 rgba:-) <(magick "$shots/$2.png" -crop 1048x64+436+154 rgba:-); } # The same title and tabs?
body() { cmp -s <(middle "$1") <(middle "$2"); } # The same below the prompt and above the line of keys?
middle() { magick "$shots/$1.png" -crop 900x500+460+260 +repage rgb:-; }
top() { cmp -s <(line "$1") <(line "$2"); } # The same first line: the title of a page with the keyboard, or the prompt?
line() { magick "$shots/$1.png" -crop 900x60+460+175 +repage rgb:-; }
told() { local what; for what in "${@:-.}"; do grep -qE "^page .*$(sed 's/[(){}]/\\&/g' <<< "$what")" "$log" || return 1; done; }
times() { [[ $(grep -cF "$2" "$log") = "$1" ]]; }
# Milliseconds until the page gets a key once more. Above all what a frame of the page takes, because the next key waits for it.
answer() {
  local before from; before=$(grep -c "Key(\"$1\")" "$log" || true); from=$(date +%s%N)
  wtype "$1"; until_yes 3 more "$before" "$1" || true; echo $((($(date +%s%N) - from) / 1000000))
}
more() { (($(grep -c "Key(\"$2\")" "$log") > $1)); }
mapped() { umbriel layers 2>/dev/null | cut -f2,4 | grep -qx $'launcher\tyes'; }
not() { ! "$@"; }
until_yes() { local i; for ((i = 0; i < $1 * 20; i++)); do "${@:2}" && return; sleep 0.05; done; return 1; }
await() { until_yes "$@" || echo "  FAIL  waited $1 s in vain for: ${*:2}"; } # When it is no point of its own.
say() { local text=$1; shift; if "$@" >/dev/null 2>&1; then echo "  ok    $text"; else echo "  FAIL  $text"; fi; }
shot() { grim "$shots/$1.png"; }
cpu() { # milliseconds of processor time in so many seconds
  local a b; a=$(awk '{ s += $1 } END { print s }' /proc/$pid/task/*/schedstat); sleep "$1"
  b=$(awk '{ s += $1 } END { print s }' /proc/$pid/task/*/schedstat); echo $(((b - a) / 1000000))
}

if [[ ${1:-} == inside ]]; then inside "$2"; exit; fi

export shots; shots=$(realpath -m "${1:-$TMPDIR/ui-pages}")
for part in "${@:2}"; do [[ " ${parts[*]} " == *" $part "* ]] || { echo "no part “$part”, only: ${parts[*]}"; exit 2; }; done
[[ $# -lt 2 ]] || parts=("${@:2}")
mkdir -p "$shots/files"
magick -size 1200x500 gradient:'#d9a441-#3a6ea5' "$shots/files/wide.png"
magick -size 300x600 plasma:'#8ec07c-#282828' "$shots/files/tall.png"
cp "$root/crates/ui/samples/too-large.png" "$shots/files/bomb.png" # 20000 x 9000 in 22 KB. Making it needs 3 GB of memory.
printf '[general]\nxwayland = false\nautostart = []\n[output.HEADLESS-1]\nmode = "1920x1080@120"\nscale = 1.25\n' > "$shots/nested.toml"
failed=0
for part in "${parts[@]}"; do
  start=$SECONDS said="$shots/said-$part"
  "$root/tools/nested" -t $limit -c "$shots/nested.toml" -- bash "$self" inside "$part" > "$said" 2>&1 || true
  echo "$part, $((SECONDS - start)) s"
  grep -v '^the end$' "$said" || true
  grep -q '^the end$' "$said" || { echo "  FAIL  it stopped before the end"; failed=1; }
  ! grep -q '^  FAIL' "$said" || failed=1
done
for part in "${parts[@]}"; do cat "$shots/memory-$part" || true; done 2>/dev/null | awk '$2 > one[$1] { one[$1] = $2 } $3 > all[$1] { all[$1] = $3 }
  END { for (n in one) printf "memory of %s: one process up to %d MB, all at once up to %d MB\n", n, one[n] / 1024, all[n] / 1024 }'
exit $failed
