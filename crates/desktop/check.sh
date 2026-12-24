#!/usr/bin/env bash
# Does desktop control work? Tries it on things of its own and says ok or FAIL for each point: windows and clipboard in a throwaway
# compositor, sound in a PipeWire that sees no hardware. Builds what it needs.
#   crates/desktop/check.sh [windows|clipboard|sound]
set -euo pipefail
shopt -s extglob
self=$(readlink -f "${BASH_SOURCE[0]}") root=$(cd "$(dirname "$self")/../.." && pwd)

ask() { local l; echo "$1" >&4; while read -r l <&5; do [[ $l == . ]] && return; echo "$l"; done; }
say() { local text=$1; shift; if "$@" > /dev/null 2>&1; then echo "  ok    $text"; else echo "  FAIL  $text"; fi; }
soon() { local i "${@:2}"; for ((i = 0; i < 100; i++)); do eval "$1" > /dev/null 2>&1 && return; sleep 0.05; done; return 1; }
# Whether the driver answers with this pattern, all lines joined by "/". The second one gives it time.
answers() { got=$(ask "$1"); got=${got//$'\n'//}; [[ $got == $2 ]] || { echo "        “$1” gave: $got" >&3; return 1; }; }
soon_answers() { soon 'answers "$q" "$a" 3> /dev/null' "q=$1" "a=$2" || answers "$1" "$2"; }
window() { foot --app-id="$1" -T "$2" "${@:3}" 2> /dev/null & soon "umbriel windows | grep -q $'\t$2\t'"; }
focused() { umbriel focused-window | grep -q "$1"; }

start() {
  exec 3>&1
  coproc driver { exec "$bin"; }
  exec 4>&"${driver[1]}" 5<&"${driver[0]}" # The ones of a coproc don't reach the parts of a pipe.
  sleep 0.5
}

at_rest() {
  local pid=$driver_PID before after; sleep 1; before=$(awk '{ s += $1 } END { print s }' /proc/$pid/task/*/schedstat); sleep 2; after=$(awk '{ s += $1 } END { print s }' /proc/$pid/task/*/schedstat)
  say "at rest it needs no processor time: $(((after - before) / 1000)) µs in 2 s" test $((after - before)) -lt 3000000
}

windows() {
  export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS
  wtype -s 60000 & # Holds a keyboard, so that the seat has a focus.
  start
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
  at_rest
}

clipboard() {
  # Never the clipboard of the person at this computer.
  [[ -n ${WAYLAND_DISPLAY:-} && $XDG_RUNTIME_DIR != /run/user/* && -S $XDG_RUNTIME_DIR/$WAYLAND_DISPLAY ]] || { echo "  FAIL  this isn't a compositor of its own"; exit 1; }
  start
  local png=$XDG_RUNTIME_DIR/a.png; { printf '\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x07\x80\0\0\x04\x38'; head -c 300000 /dev/urandom; } > "$png"
  copy() { wl-copy "$@" > /dev/null 2>&1; }
  say "nothing copied, nothing listed" answers "> clipboard" "The clipboard history is empty*"
  copy "first thing"; say "a copy is listed" soon_answers "? clipboard" "first thing | just now | *"
  copy "second thing"; say "the newest first" soon_answers "? clipboard" "second thing |*/first thing |*"
  copy "   "; copy --sensitive "a password"; head -c 2000000 /dev/zero | tr '\0' x | copy; sleep 0.5; copy "third"
  say "nothing blank, secret or huge" soon_answers "? clipboard" "third | just now | +([0-9])/second thing | just now | +([0-9])/first thing | just now | +([0-9])"
  say "search" answers "? clipboard thing sec" "second thing |*"; say "only there" answers "? second" ""
  say "Enter copies it again" answers "! clipboard first" "first thing*"; say "and it can be pasted" soon '[[ $(timeout 2 wl-paste -n) == "first thing" ]]'
  say "it is the newest then" answers "? clipboard" "first thing |*/third |*/second thing |*"
  copy -t image/png < "$png"; say "a picture" soon_answers "? clipboard image" "Image, 1920 × 1080 | PNG, 301 kB, just now |*"
  copy "after it"; say "text after it" soon_answers "? clipboard" "after it |*"
  ask "! clipboard image" > /dev/null; say "the picture comes back as it was" soon "timeout 2 wl-paste -t image/png | cmp - '$png'"
  timeout 2 wl-paste -t image/png | head -c 1 > /dev/null || true; say "a program that stops reading does no harm" answers "? clipboard image" "Image*"
  wl-copy --foreground "stuck" & local stuck=$!; sleep 0.3; kill -STOP $stuck
  copy "after a stuck one"; say "nor one that never answers" soon_answers "? clipboard" "after a stuck one |*"; kill -KILL $stuck
  say "clear" answers "> clipboard clear" "The clipboard history is empty*"; say "is empty" answers "? clipboard" ""
  at_rest
}

# In namespaces of its own. Everything it starts ends with it. PipeWire looks clients up in /proc, so that has to be its own too.
sound() {
  local dir=$1; mkdir -p "$dir"/{dev,run,home,config/pipewire/pipewire.conf.d,config/wireplumber/wireplumber.conf.d}; chmod 700 "$dir/run"
  mount -t tmpfs -o mode=755 none "$dir/dev"
  for f in null zero full random urandom; do touch "$dir/dev/$f"; mount --bind "/dev/$f" "$dir/dev/$f"; done
  mount --rbind "$dir/dev" /dev
  export XDG_RUNTIME_DIR=$dir/run PIPEWIRE_RUNTIME_DIR=$dir/run PIPEWIRE_REMOTE=$dir/run/pipewire-0 HOME=$dir/home XDG_CONFIG_HOME=$dir/config XDG_STATE_HOME=$dir/state
  export DBUS_SESSION_BUS_ADDRESS=unix:path=$dir/none DBUS_SYSTEM_BUS_ADDRESS=unix:path=$dir/none; unset WAYLAND_DISPLAY DISPLAY
  # Never go on when any of this didn't work: the next commands would change the volume of the person at this computer.
  [[ ! -e /dev/snd && ! -e $PIPEWIRE_REMOTE && $PIPEWIRE_REMOTE == "$dir"/* ]] || { echo "  FAIL  this isn't a sound server of its own"; exit 1; }
  start
  say "without PipeWire it says so" answers "> volume" "PipeWire, which plays the sound, isn't running/failed*"

  echo 'wireplumber.profiles = { main = { hardware.audio = disabled hardware.bluetooth = disabled hardware.video-capture = disabled } }' > "$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d/none.conf"
  fake() { echo "{ factory = adapter args = { factory.name = support.null-audio-sink node.name = \"$1\" node.description = \"$2\" media.class = $3 audio.position = \"FL,FR\" object.linger = true } }"; }
  { echo "context.objects = ["; fake a "Fake speakers" Audio/Sink; fake b "Fake [old] headphones" Audio/Sink; fake c "Fake microphone" Audio/Source/Virtual; echo "]"; } > "$XDG_CONFIG_HOME/pipewire/pipewire.conf.d/fake.conf"
  env -u PIPEWIRE_REMOTE pipewire 2> "$dir/pipewire.log" & soon "[[ -S $PIPEWIRE_REMOTE ]]"
  wireplumber 2> "$dir/wireplumber.log" & soon "wpctl status | grep -q '\* .*Fake microphone'"
  real() { wpctl status | grep -F "$1"; }
  say "it finds the speakers" answers "> volume" "Progress { value: 1.0, label: \"Fake speakers: 100 %\" }"
  say "volume 30" answers "> volume 30" "*Fake speakers: 30 %*"; say "PipeWire agrees" eval "real 'Fake speakers' | grep -qF '[vol: 0.30]'"
  say "a step up" answers "> volume +5" "*: 35 %*"
  say "mute" answers "> mute" "*muted, at 35 %*"; say "PipeWire agrees" eval "real 'Fake speakers' | grep -qF '0.35 MUTED]'"
  say "louder ends the silence" answers "> volume 40" "*: 40 %*"
  say "the outputs" answers "> output" "Fake speakers | in use, 40 % | 0/Fake \[old\] headphones | 100 % | 0"
  say "another output" answers "> output old" "Sound comes from Fake \[old\] headphones"
  say "is in use then" soon_answers "> volume" "*headphones: 100 %*"
  say "the microphone" answers "> mic mute" "*Fake microphone: muted*"; say "the speakers don't care" answers "> volume" "*headphones: 100 %*"
}

if [[ ${1:-} == inside ]]; then "${@:2}"; echo "the end"; exit; fi
bin=$(cd "$root" && cargo build --offline -q -p launcher-desktop --example desktop --message-format=json | jq -r 'select(.target.name == "desktop" and .executable) | .executable'); export bin
code=0
for part in ${1:-windows clipboard sound}; do
  echo "$part"; dir=$(mktemp -d "${TMPDIR:-/tmp}/check.XXXXXX")
  case $part in
    windows | clipboard) said=$("$root/tools/nested" -t 60 -- bash "$self" inside "$part") || true ;;
    sound) said=$(timeout 60 unshare --user --map-root-user --mount --pid --mount-proc --fork --kill-child bash "$self" inside sound "$dir") || true ;;
  esac
  grep -v '^the end$' <<< "$said" || true
  grep -q '^the end$' <<< "$said" || { echo "  FAIL  it stopped before the end"; code=1; }
  if grep -q FAIL <<< "$said"; then code=1; fi
done
exit $code
