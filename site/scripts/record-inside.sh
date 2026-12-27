#!/usr/bin/env bash
# Asks the launcher itself, inside tools/nested. Started by record.sh, never by hand:
#   record-inside.sh <folder with the programs> <folder for the answers> commands|settings|plugins|answers|steps [file with lines]
set -uo pipefail
case $HOME in */nested.*) ;; *) echo "not inside tools/nested, stop" >&2; exit 1 ;; esac
export PATH=$1:$PATH O=$2/$3 SHELL; SHELL=$(command -v bash); mkdir -p "$O"
ask() { timeout 20 launcher run --wait " $1" > "$O/$2.txt" 2>&1; }   # the space in front: nothing of it is saved
hex() { printf %s "$1" | od -An -tx1 | tr -d ' \n'; }                # any line as the name of a file
export -f ask hex
all() { xargs -d '\n' -P 6 -I{} bash -c 'ask "$2$1" "$(hex "$1")"' _ {} "${1:-}"; }   # those that don't depend on each other
launcher start > /dev/null 2>&1 &
for _ in {1..100}; do launcher run --wait ' echo ready' 2> /dev/null | grep -q ready && break; sleep .05; done

case $3 in
  commands)
    ask help _all
    # A command stands at the start of its line in small letters, and “$” too. The titles of the groups begin with a capital letter.
    sed '1d' "$O/_all.txt" | grep -E '^([a-z]+( |$)|\$ )' | cut -d' ' -f1 | all 'help ' ;;
  settings)
    ask config _all
    sed -n '/^Setting/,/^“/p' "$O/_all.txt" | sed '1d;$d' | cut -f1 | all 'config ' ;;
  plugins)
    printf '%s\n' 'plugin get' 'plugin get all' plugin 'plugin new hello' 'plugin new hello-js js' | all
    printf '%s\n' todo notes weather feeds currency | all 'plugin info '
    ask 'hello Ada' _hello   # the page says that it runs at once, and what it answers
    for p in hello hello-js; do cp -r "$XDG_DATA_HOME/launcher/plugins/$p" "$O/"; done ;;
  answers) date +%F > "$O/_day.txt"; all < "$4" ;;
  steps) n=0; while IFS= read -r line; do n=$((n+1)); ask "$line" "$n-$(hex "$line")"; done < "$4" ;;   # each one after the other: “undo” needs what came before
esac
launcher version > "$O/_version.txt"; launcher quit > /dev/null 2>&1
