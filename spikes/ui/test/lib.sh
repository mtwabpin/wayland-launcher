# Shared by check.sh and measure.sh, and by the scripts they run inside the test compositor.
here=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
root=$(cd "$here/../.." && pwd)
: "${TMPDIR:=/tmp}"
export TMPDIR
# Programs to test: UI_BIN, or what `nix build .#spike-ui` makes.
if [[ -z ${UI_BIN:-} ]]; then
  UI_BIN=$(nix build --no-link --print-out-paths --max-jobs 1 --cores 4 "$root#spike-ui")/bin
fi
export UI_BIN
kit=$UI_BIN/ui-testkit

# nested CONFIG SECONDS FUNCTION [ARG...]: run a function of the calling script inside a throwaway compositor.
nested() {
  local config=$1 limit=$2; shift 2
  "$root/tools/nested" -t "$limit" -c "$here/test/$config.toml" -- bash "$self" inside "$@"
}

# The compositor greets a new home folder with its list of keys, which swallows the first click.
settle() { umbriel msg cheatsheet-close >/dev/null 2>&1 || true; sleep 0.2; }
