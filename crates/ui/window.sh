#!/usr/bin/env bash
# Do the settings under [window] do what they say? The real program with a home of its own for each part, driven with real keys in a throwaway compositor.
# Edges and heights are measured in pictures of it. Says ok or FAIL for each point.
#   crates/ui/window.sh [folder for pictures]      after `tools/build`
# ONLY="width place": only these parts. Each has a compositor of its own and needs nothing from the others.
# UI_BIN: a folder with other programs to test, also a package.
set -euo pipefail
self=$(readlink -f "${BASH_SOURCE[0]}") root=$(cd "$(dirname "$self")/../.." && pwd)
: "${TMPDIR:=/tmp}"; export bin=${UI_BIN:-$root/drops/build}; [[ -d $bin/bin ]] && bin=$bin/bin
limit=70 # Seconds for one part.
parts=(width empty log trouble lines)
# The screens of a part: size and scale. All others have the first one.
declare -A screens=([all]="1920x1080 1")

# ---------- the parts ----------

width() {
  begin; is "840 as before" 840 "$(wide)"
}

# What is off takes no space, and nothing flickers when the first letter comes and goes.
empty() {
  app Zebra; export LAUNCHER_TRACE=1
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
  is "one that comes meanwhile waits" "$one" "$(tall)" 0
  hide; show; say "for the next window" test "$(tall)" != "$one"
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
  say "and the keys at the left" test "$(last_line bottom left)" = "$(last_line none left)"
  wtype z; sleep 0.4; shot typed; say "also below results" test "$(colors right typed)" -gt 1; wtype -k BackSpace; sleep 0.3
  line '$ status 0'; again gone; is "without one there are only the keys" 1 "$(colors right gone)" 0
  line '$ window keys=false'; again alone; alone=$(tall)
  line '$ status 5'; again only; is "without keys the last line is there for one of them" "$none" "$(tall)" 0
  line '$ status 0'; again alone; is "and only for that" "$alone" "$(tall)" 0
  line '$ window lines=log'; line '$ status 5'; again log; say "log: they are above the log" test "$(tall)" -gt $((alone + 80))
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
# An app that is made up. Starting it leaves a file.
app() { printf '[Desktop Entry]\nType=Application\nName=%s\nExec=touch %s/started\n' "$1" "$shots" > "$XDG_DATA_HOME/applications/${1,,}.desktop"; }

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
  mkdir -p "$XDG_DATA_HOME/applications"; export XDG_DATA_DIRS="$shots/none"
  "$part"; echo "the end"
}
export part scale shots
if [[ ${1:-} == inside ]]; then inside; exit; fi

shots=$(realpath -m "${1:-$TMPDIR/ui-window}"); mkdir -p "$shots"; read -ra some <<< "${ONLY:-${parts[*]}}"; failed=0
for part in "${some[@]}"; do [[ " ${parts[*]} " == *" $part "* ]] || { echo "no part “$part”, only: ${parts[*]}"; exit 2; }; done
for part in "${some[@]}"; do
  start=$SECONDS; read -r mode scale <<< "${screens[$part]:-${screens[all]}}"
  printf '[general]\nxwayland = false\nautostart = []\n[output.HEADLESS-1]\nmode = "%s@120"\nscale = %s\n' "$mode" "$scale" > "$shots/nested-$part.toml"
  "$root/tools/nested" -t $limit -c "$shots/nested-$part.toml" -- bash "$self" inside > "$shots/said-$part" 2>&1 || true
  echo "$part, $mode with scale $scale, $((SECONDS - start)) s"
  grep -v '^the end$' "$shots/said-$part" || true
  grep -q '^the end$' "$shots/said-$part" || { echo "  FAIL  it stopped before the end"; failed=1; }
  ! grep -q '^  FAIL' "$shots/said-$part" || failed=1
done
echo "pictures: $shots"
exit $failed
