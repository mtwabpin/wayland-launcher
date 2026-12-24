#!/usr/bin/env bash
# Does desktop control work? Tries it in a throwaway compositor and says ok or FAIL for each point. Builds what it needs.
#   crates/desktop/check.sh
set -euo pipefail
self=$(readlink -f "${BASH_SOURCE[0]}") root=$(cd "$(dirname "$self")/../.." && pwd)

ask() { local l; echo "$1" >&4; while read -r l <&5; do [[ $l == . ]] && return; echo "$l"; done; }
say() { local text=$1; shift; if "$@" > /dev/null 2>&1; then echo "  ok    $text"; else echo "  FAIL  $text"; fi; }
soon() { local i "${@:2}"; for ((i = 0; i < 100; i++)); do eval "$1" > /dev/null 2>&1 && return; sleep 0.05; done; return 1; }
# Whether the driver answers with this pattern, all lines joined by "/". The second one gives it time.
answers() { got=$(ask "$1"); got=${got//$'\n'//}; [[ $got == $2 ]] || { echo "        “$1” gave: $got" >&3; return 1; }; }
soon_answers() { soon 'answers "$q" "$a" 3> /dev/null' "q=$1" "a=$2" || answers "$1" "$2"; }
window() { foot --app-id="$1" -T "$2" "${@:3}" 2> /dev/null & soon "umbriel windows | grep -q $'\t$2\t'"; }
focused() { umbriel focused-window | grep -q "$1"; }

inside() {
  exec 3>&1
  export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS
  wtype -s 60000 & # Holds a keyboard, so that the seat has a focus.
  coproc driver { exec "$bin"; }
  exec 4>&"${driver[1]}" 5<&"${driver[0]}" # The ones of a coproc don't reach the parts of a pipe.
  sleep 0.5
  say "no windows, no results" answers "? thing" ""
  window org.test.One "First thing" sleep 60; window two "Second thing" sleep 60; window three Third sh -c 'read -r; printf "\033]0;Renamed\007"; sleep 60'
  say "new windows are found, the one in use last" soon_answers "? thing" "Second thing | Two | 680/First thing | One | 680"
  say "the name of the app finds a window" soon_answers "? thr" "Third | Three | 780"
  say "Enter brings a window to the front" answers "! first" "First thing*"
  say "and the compositor agrees" soon "focused 'First thing'"
  say "then it is the one in use" soon_answers "? thing" "Second thing | Two | 680/First thing | One | 680"
  say "focus by command" answers "> focus renamed" "No open window fits*"
  ask "> focus third" > /dev/null; soon "focused Third"; wtype -k Return
  say "a new title counts at once" soon_answers "> windows renamed" "Renamed | Three | 780"
  say "the old one no longer does" answers "? thir" ""
  say "close asks when several fit" answers "> close thing" "2 windows fit*First thing*Second thing*"
  say "workspaces" soon_answers "> workspace" "1 | shown |*/2 |  |*"
  ask "> workspace 2" > /dev/null
  say "switching to one" soon_answers "> workspace" "1 |  |*/2 | shown |*"
  window four Fourth sleep 60
  say "windows elsewhere stay in the list" answers "> windows" "*First thing*Second thing*"
  ask "! second" > /dev/null
  say "and focus switches the workspace" soon "umbriel workspaces | grep -q '^\*.* 1 .*focused' && focused 'Second thing'"
  say "a workspace that doesn't exist" answers "> workspace 77" "There is no workspace*"
  say "close by command" answers "> close second" "Asked Two*"
  say "the window is gone" soon "! umbriel windows | grep -q Second"
  say "and no longer found" soon_answers "? second" ""
  ask "! close first" > /dev/null
  say "Enter on “close first” closes it" soon "! umbriel windows | grep -q First"
  sleep 1; pid=$driver_PID
  local before after; before=$(awk '{ s += $1 } END { print s }' /proc/$pid/task/*/schedstat); sleep 2; after=$(awk '{ s += $1 } END { print s }' /proc/$pid/task/*/schedstat)
  say "at rest it needs no processor time: $(((after - before) / 1000)) µs in 2 s" test $((after - before)) -lt 3000000
}

if [[ ${1:-} == inside ]]; then inside; echo "the end"; exit; fi
bin=$(cd "$root" && cargo build --offline -q -p launcher-desktop --example desktop --message-format=json | jq -r 'select(.target.name == "desktop" and .executable) | .executable'); export bin
said=$("$root/tools/nested" -t 60 -- bash "$self" inside) || true
grep -v '^the end$' <<< "$said"
grep -q '^the end$' <<< "$said" || { echo "  FAIL  it stopped before the end"; exit 1; }
! grep -q FAIL <<< "$said"
