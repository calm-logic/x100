#!/usr/bin/env bash
# The Agents tab and the side panel in the real window, on an X display the caller names and owns,
# such as a private Xvfb: x100d on the fake clock playing the Fernleaf script of x100-orch's tests,
# and x100-app, captured with xwd. The builder starts the project with the brief "Launch Fernleaf";
# the project lead forms three leads and they start workers. The shots:
#   agents-tab      the Agents tab: the tree of runs from the project lead, each named by its task
#   agents-run      a run opened from the tree: its one-line header over its whole thread
#   agents-folded   the same tree with a node folded
#   side-panel      a delegation's row in the lead's chat opened: the run's thread beside the chat
# Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first. The binaries are
# read from $CARGO_TARGET_DIR/debug, or target/debug when it is not set.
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
bin=${CARGO_TARGET_DIR:-$root/target}/debug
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
until [[ -S $sock ]]; do sleep 0.2; done
x100() { "$bin/x100" --socket "$sock" "$@"; }
# Where no sandbox can be made, no connection would start without this.
python3 -I "$here/run-uncontained.py" "$sock"

window() {
  for w in $(xwininfo -root -tree | grep '"x100' | awk '{print $1}'); do
    if [[ $(xprop -id "$w" _NET_WM_PID | awk '{print $3}') == "$app" ]] &&
      xwininfo -id "$w" | grep -q IsViewable; then
      echo "$w"
      return
    fi
  done
}
project=$(x100 new --name "Fernleaf")
brief_spec "$work/projects/fernleaf"
RUST_LOG=info "$bin/x100-app" --socket "$sock" >>"$work/app.log" 2>&1 &
app=$!
until [[ -n $(window) ]]; do sleep 0.2; done
sleep 7
id=$(window)
drive() { python3 -I "$here/xtest.py" "$id" "$@"; }
shot() {
  xwd -root -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}

# The builder sends the brief; the script runs to its end and the agents wait.
x100 send --project "$project" "Launch Fernleaf" >/dev/null
sleep "${PAGES_SETTLE:-25}"
shot agents-tab
# Build the API, Tech's run: its header line over its thread, beside the tree.
drive move 720 127 sleep 0.4 click 720 127 sleep "${PAGES_THREAD_SETTLE:-6}"
shot agents-run
# Its chevron folds the two runs under it.
drive move 643 127 sleep 0.4 click 643 127 sleep 1
shot agents-folded
# The lead's "Delegated Build the site" row opens that run in the side panel beside the chat. The chat
# is scrolled to its top first. Where the group of the delegation's x100 outcome lands after the row
# rather than before it, the row is one higher and this click opens that group instead.
drive move 380 300 scroll 380 300 -60 sleep 2 move 300 387 sleep 0.4 click 300 387 sleep "${PAGES_THREAD_SETTLE:-6}"
shot side-panel
