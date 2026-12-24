#!/usr/bin/env bash
# `find` in the headless test compositor, with planted files and a planted viewer: never in the real session, never with real files.
#   tools/build && FIND_OUT=/some/folder crates/files/tests/nested.sh [folder with the programs, else drops/build]     pictures land in $FIND_OUT
set -uo pipefail
root=$(readlink -f "$(dirname "$(readlink -f "$0")")/../../.."); bin=$(readlink -f "${1:-$root/drops/build}"); ulimit -c 0
if [[ -z ${INSIDE:-} ]]; then
  export INSIDE=1 FIND_OUT=${FIND_OUT:-$(mktemp -d)}; mkdir -p "$FIND_OUT"; echo "pictures: $FIND_OUT"
  exec "$root/tools/nested" -t 40 -- bash "$(readlink -f "$0")" "$bin"
fi

# From here on inside the nested compositor. HOME is its own folder, and there is no session bus, so no file manager either.
planted=$HOME/planted docs="$HOME/Documents/Taxes 2025" state=$XDG_STATE_HOME/launcher
mkdir -p "$planted"/{data/applications,data/mime,bin} "$docs/old" "$HOME/Pictures" "$HOME/elsewhere"
touch "$docs/tax return.txt" "$docs/old/letter to the tax office.txt" "$HOME/Pictures/Tax receipt.txt" "$HOME/elsewhere/tax outside.txt" "$docs/.tax-hidden"
printf '50:text/plain:*.txt\n' > "$planted/data/mime/globs2"
printf '[Desktop Entry]\nType=Application\nName=Viewer\nIcon=none\nExec=planted-viewer %%f\nMimeType=text/plain;\n' > "$planted/data/applications/viewer.desktop"
printf '#!%s\nprintf "%%s\\n" "$@" > %q\n' "$(command -v bash)" "$planted/args" > "$planted/bin/planted-viewer"; chmod +x "$planted/bin/planted-viewer"
export PATH="$planted/bin:$bin:$PATH" XDG_DATA_DIRS="$planted/data"
failed=0
ok() { if eval "$2" > /dev/null 2>&1; then echo "ok    $1"; else echo "FAIL  $1"; failed=1; fi; }
until_() { for _ in {1..60}; do eval "$1" > /dev/null 2>&1 && return; sleep 0.05; done; return 1; }
picture() { sleep 0.4; grim "$FIND_OUT/$1.png"; }
again() { launcher quit; sleep 0.3; launcher toggle; until_ 'launcher status | grep -q shown'; sleep 0.5; }
wlr-randr --output "$(wlr-randr | head -1 | cut -d' ' -f1)" --custom-mode 1920x1080 --scale 1.25
wtype -s 39000 & # Holds a keyboard, see tools/e2e.
wtype -k Escape; sleep 0.3 # Closes the compositor's own welcome.

ok "starts" "launcher toggle && until_ 'launcher status | grep -q shown'"; sleep 0.5
wtype tax; picture 1-ordinary-search-without-files
wtype -k Escape; sleep 0.2; wtype 'find tax'; picture 2-find-tax
wtype -k Return
ok "Enter opens the best one with its app" "until_ '[[ -s $planted/args ]]' && grep -qix -- '.*/tax re.*\.txt' $planted/args"
ok "the window hides" "until_ 'launcher status | grep -q hidden'"
again; wtype 'find letter'; sleep 0.4; wtype -k Right; picture 3-what-else-can-be-done
again; wtype find; picture 4-find-alone; wtype -k Return; sleep 0.3; picture 5-where-it-looks
launcher run --wait '$ echo kept' > /dev/null
ok "it can quit" "launcher quit"; sleep 0.5
ok "an ordinary line is on the disk" "grep -rqa 'echo kept' '$state'"
ok "no name and no typed word is" "! grep -rqai 'tax\|letter' '$state' '$XDG_CACHE_HOME'"
ok "it says nothing bad" "[[ ! -s $state/output.log ]]"; cat "$state/output.log" 2> /dev/null
exit $failed
