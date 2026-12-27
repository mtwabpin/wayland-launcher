#!/usr/bin/env bash
# Takes the pictures inside tools/nested, with made-up data. Started by pictures.sh, never by hand:
#   pictures-inside.sh <folder with the programs> <folder for the pictures> <theme> log|ask|wallpaper|settings|agenda
set -uo pipefail
case $HOME in */nested.*) ;; *) echo "not inside tools/nested, stop" >&2; exit 1 ;; esac
export PATH=$1:$PATH SHELL; SHELL=$(command -v bash); O=$2 theme=$3 part=$4
run() { timeout 15 launcher run --wait " $1" > /dev/null 2>&1; }
open() { launcher status 2> /dev/null | grep -q shown || launcher toggle; for _ in {1..60}; do launcher status 2> /dev/null | grep -q shown && break; sleep .05; done; sleep .5; }
close() { for _ in {1..5}; do launcher status | grep -q shown || return; wtype -k Escape; sleep .15; done; }
page() { open; wtype "$1"; sleep .5; wtype -k Return; sleep "${2:-1}"; }
shot() { grim "$O/$1-$theme.png"; }
wtype -s 80000 & wtype -k Escape; sleep .2   # a keyboard, for as long as this runs
wlr-randr --output "$(wlr-randr | head -1 | cut -d' ' -f1)" --custom-mode 2400x1500 --scale 2; sleep .3
open; run "theme gruvbox$([[ $theme == light ]] && echo -light)"
run 'wallpaper koi'; launcher run --wait clear > /dev/null; close
case $part in
  log)
    sleep 1; shot koi
    for line in '18 * 1.21' '5 ft 3 in to cm' 'next friday'; do launcher run --wait "$line" > /dev/null; done
    launcher run 'timer 25m tea'; sleep .3   # with --wait it would wait for the tea
    open; shot log ;;
  ask) page 'plugin add weather'; shot ask ;;
  wallpaper) run 'wallpaper mountains'; page wallpaper 1.5; shot wallpaper ;;
  settings) page 'settings window'; shot settings ;;
  agenda)
    day() { date -d "$1" +%Y%m%d; }
    printf 'BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//example//EN\r\n' > "$HOME/example.ics"
    event() { printf 'BEGIN:VEVENT\r\nUID:%s@example.org\r\nDTSTART:%s\r\nDTEND:%s\r\nSUMMARY:%s\r\nLOCATION:%s\r\nEND:VEVENT\r\n' "$1" "$2" "$3" "$4" "$5" >> "$HOME/example.ics"; }
    event 1 "$(day tomorrow)T100000" "$(day tomorrow)T103000" 'Planning' 'Room 2'
    event 2 "$(day '2 days')T183000" "$(day '2 days')T200000" 'Choir practice' 'Town hall'
    event 3 "$(day '4 days')T123000" "$(day '4 days')T133000" 'Lunch with Sam' 'Corner café'
    printf 'END:VCALENDAR\r\n' >> "$HOME/example.ics"
    run "agenda add $HOME/example.ics"; run 'plugin add todo'; run 'plugin allow todo'
    run 'todo water the plants tomorrow #home'; run 'todo return library books #errands'
    launcher run --wait 'remind tomorrow 20:00 bins out' > /dev/null   # without the space in front: the agenda leaves private ones out
    page 'agenda page'; shot agenda ;;
esac
launcher quit > /dev/null 2>&1
