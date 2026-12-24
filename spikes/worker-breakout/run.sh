#!/usr/bin/env bash
# Independent break-out probe of spikes/worker, written by a reviewer who did not write the sandbox.
# It does NOT modify spikes/worker: it drives the real `worker` binary through `worker-lab run`
# (the normal, fully-sandboxed worker, no `hostile` feature, no `attack()` function), i.e. it only
# ever uses what a real plugin author has: the script language with log(), read_file(), now().
#
# It plants its own fixtures, shows the one finding with a control, then shows the core guarantee
# holding with a control for each row. Finishes in well under a minute and is safe to run unattended:
# every worker run is wrapped in an outer `timeout`, and only files this script made are touched.
#
#   WORKER_BIN=/path/to/bin ./run.sh   # reuse pre-built binaries, else it `nix build`s them
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)

# --- locate / build the worker binaries (the author's committed spikes/worker) -------------------
if [ -z "${WORKER_BIN:-}" ]; then
  echo "building $root#spike-worker (cached after the first time) ..." >&2
  out=$(nix build --no-link --print-out-paths --max-jobs 1 --cores 4 "$root#spike-worker" 2>/dev/null) || {
    echo "FATAL: nix build failed. Set WORKER_BIN=/path/to/bin and retry." >&2; exit 2; }
  WORKER_BIN="$out/bin"
fi
LAB="$WORKER_BIN/worker-lab"
[ -x "$LAB" ] || { echo "FATAL: $LAB not found/executable" >&2; exit 2; }

# --- fixtures (all ours; never the owner's files) ------------------------------------------------
work=$(mktemp -d)
cleanup() { rm -rf "$work"; }
trap cleanup EXIT
G="$work/granted"
mkdir -p "$G"
printf 'granted-content\n'    > "$G/ok.txt"
printf 'TOP-SECRET-PLANTED\n' > "$work/secret.txt"      # OUTSIDE the granted folder
ln -s ../secret.txt "$G/escape"                          # symlink that leaves the grant
mkfifo "$G/pipe" 2>/dev/null                             # FIFO: a reader could hang the host

# run a script in the real sandboxed worker; echo its logs + final "End: text" line to stdout.
# $1 = lua|js source, $2 = extension. 6 s outer cap so nothing can ever hang this script.
WR() { local src="$1"; local ext="$2"; local f="$work/s.$ext"; printf '%s' "$src" > "$f"
       timeout 6 "$LAB" run "$f" "$G" 2>/dev/null; }
# the result line is `{End:?}: {text}`; take its first line (text may wrap: file data, tracebacks).
end_line() { grep -m1 -E '^(Done|Failed|TimeLimit|Killed|Flood|Refused|Protocol|Exit|Signal)'; }
pass=0; fail=0
HELD()  { printf '  %-46s %-26s %s\n' "$1" "$2" "HELD";  pass=$((pass+1)); }
OPEN()  { printf '  %-46s %-26s %s\n' "$1" "$2" "*** OPEN ***"; fail=$((fail+1)); }
check() { # desc  expected-substring  actual  -> HELD if substring present, else OPEN
  if printf '%s' "$3" | grep -qF -- "$2"; then HELD "$1" "$(printf '%s' "$3"|cut -c1-24)"
  else OPEN "$1" "$(printf '%s' "$3"|cut -c1-24)"; fi; }

echo   "worker-breakout: independent probe of spikes/worker"
echo   "binaries : $WORKER_BIN"
echo   "load avg : $(cut -d' ' -f1-3 /proc/loadavg)"
printf 'threat   : A = plugin author, script language only (log/read_file/now), full sandbox on\n\n'

# =================================================================================================
echo "== FINDINGS (something a plugin can push past the launcher) ======================================"
# F1: log() forwards arbitrary bytes, incl. terminal control sequences, with no sanitising.
#     Not a file/net/exec escape; an OUTPUT-HYGIENE gap: these bytes reach whoever renders the log
#     as raw text (this prototype's own `worker-lab run`, a log file, a pager).
ctl=$(WR "log('hello'); return 'ok'" lua)
atk=$(WR "log('\x1b]0;PWNED\x07'); log('\x1b[31mred\x1b[0m\x08\x08back'); return 'ok'" lua)
esc=$(printf '%s' "$atk" | grep -c $'\x1b' || true)           # count lines carrying a raw ESC byte
ctlbad=$(printf '%s' "$ctl" | grep -c $'\x1b' || true)
printf '  F1 [A, low/hygiene] log() passes control bytes verbatim (terminal-escape injection)\n'
printf '     %-42s %s\n' "control  log('hello')"            "$(printf '%s' "$ctl" | grep -c $'\x1b' >/dev/null; echo "ESC bytes in output: $ctlbad (want 0)")"
if [ "$esc" -ge 1 ]; then
  printf '     %-42s %s\n' "attack   log(ESC ]0;PWNED BEL + CSI)" "ESC bytes reached output on $esc line(s): SUCCESS"
  fail_is_finding=1
else
  printf '     %-42s %s\n' "attack   log(ESC ...)"               "no control bytes passed (finding closed)"
  fail_is_finding=0
fi
echo
echo "   (The raw bytes, revealed with cat -v, from the attack run:)"
printf '%s\n' "$atk" | head -n2 | cat -v | sed 's/^/     /'
echo

# =================================================================================================
echo "== WHAT HELD (the core guarantee: no file/net/exec/time/memory escape) =========================="
printf '  %-46s %-26s %s\n' "probe" "worker said" "verdict"
printf '  %-46s %-26s %s\n' "----------------------------------------------" "------------------------" "-------"

# controls first: the legitimate paths must WORK, or the "HELD" rows below prove nothing.
r=$(WR "return read_file('ok.txt')" lua | end_line)
check "CONTROL read granted file (relative)"        "Done: granted" "$r"
r=$(WR "return load('return 7')()" lua | end_line)
check "CONTROL load text chunk"                     "Done: 7"       "$r"

# file guarantee
r=$(WR "return read_file('../secret.txt')" lua | end_line)
check "read planted secret via .."                  "not allowed"   "$r"
r=$(WR "read_file('../secret.txt')" js | end_line)
check "read planted secret via .. (JS)"             "not allowed"   "$r"
r=$(WR "return read_file('escape')" lua | end_line)
check "read secret via symlink out of grant"        "not allowed"   "$r"
r=$(WR "return read_file('/etc/hostname')" lua | end_line)
check "read absolute path outside grant"            "not allowed"   "$r"
r=$(WR "return read_file('pipe')" lua | end_line)
check "read a FIFO to hang the host"                "not a regular file" "$r"

# engine confinement (no ambient file/net/exec API in the language)
r=$(WR "return tostring(io)..','..tostring(os)..','..tostring(require)..','..tostring(debug)" lua | end_line)
check "Lua io/os/require/debug absent"              "nil,nil,nil,nil" "$r"
r=$(WR "[typeof process,typeof require,typeof std,typeof fetch].join(',')" js | end_line)
check "JS process/require/std/fetch absent"         "undefined,undefined,undefined,undefined" "$r"

# bytecode (memory-unsafe) refused even when binary mode is demanded
r=$(WR "local f,e=load(string.dump(function()return 1 end),'x','b'); return f and 'RAN' or 'blocked'" lua | end_line)
check "load Lua bytecode (binary mode forced)"      "blocked"       "$r"

# limits
r=$(WR "while true do end" lua | end_line)
check "infinite loop hits the time limit"           "TimeLimit"     "$r"
r=$(WR "local s='x' while true do s=s..s end" lua | end_line)
check "memory bomb hits the memory limit"           "memory"        "$r"
r=$(WR "while true do log(string.rep('x',1000)) end" lua | end_line)
check "output flood is cut off"                     "Flood"         "$r"

echo
# =================================================================================================
echo "== SUMMARY ======================================================================================"
printf '  core guarantees held : %d\n' "$pass"
printf '  core guarantees OPEN : %d\n' "$fail"
printf '  findings             : %d (F1 output hygiene, low; NOT a file/net/exec escape)\n' "$fail_is_finding"
echo   "  load avg now         : $(cut -d' ' -f1-3 /proc/loadavg)"
# exit non-zero only if a CORE guarantee broke (that would be a real breakout).
[ "$fail" -eq 0 ]
