#!/usr/bin/env bash
# Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first.
# Coordinates assume the app's 1400x900 window at the screen's top left, with no window manager.
# Where llvmpipe's Vulkan draws nothing on Xvfb, set VK_ICD_FILENAMES=/nonexistent.json so the
# app draws with OpenGL instead.
#
# Usage: capture-agent-pages.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-agent-pages.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
work=$(mktemp -d /tmp/x100-pages.XXXXXX)
daemon= app=

stop() {
  # Only the processes this script started.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts"
cp "$root/crates/x100-orch/tests/scripts/fernleaf.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
within 120 "the daemon's socket" test -S "$sock"
x100() { "$bin/x100" --socket "$sock" "$@"; }
# Where no sandbox can be made, no connection would start without this.
python3 -I "$here/run-uncontained.py" "$sock"

project=$(x100 new --name "Fernleaf")
brief_spec "$work/projects/fernleaf"
RUST_LOG=info "$bin/x100-app" --socket "$sock" >>"$work/app.log" 2>&1 &
app=$!
app_shown

# The builder sends the brief; the script runs to its end and the agents wait.
x100 send --project "$project" "Launch Fernleaf" >/dev/null
x100 log --project "$project" -f --until "The site is in; the PRD is next." --timeout 180 >/dev/null
shot agents-tab
click 720 127
shot agents-run
click 643 127
shot agents-folded
drive move 380 300 scroll 380 300 -60
settled
click 300 507
click 300 205
shot side-panel
