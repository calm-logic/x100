#!/usr/bin/env bash
# The Team tab's pages in the real window, on an X display the caller names and owns, such as a
# private Xvfb: x100d on the fake clock playing the Fernleaf script of x100-orch's tests, and
# x100-app, captured with xwd. The builder starts the project with the brief "Launch Fernleaf";
# the project lead forms three leads and they start workers. The shots:
#   team-project-lead      the project lead's page, a headerless table of the agents working, one grey idle row
#   agent-worker    a lead's page: its header, its whole thread, a link to its current task
#   agent-skills, agent-events
#                   the icon buttons of that header, each opening its pane beside the thread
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
bin=$root/target/debug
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
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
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

# The builder starts the project with the brief; the script runs to its end and the agents wait.
drive click 700 420 sleep 0.5 type "Launch Fernleaf" sleep 0.4 key Return
for _ in $(seq 60); do [[ -n $(x100 projects) ]] && break; sleep 0.5; done
project=$(x100 projects | head -1 | cut -f1)
[[ -n $project ]] || { echo "capture-agent-pages: the message made no project" >&2; exit 1; }
sleep "${PAGES_SETTLE:-25}"
shot team-project-lead
# Product holds a task: its page is its header over its thread, with the task linked above it.
# It is given time to read the thread in before the shot, so the shot has the thread in it.
drive move 720 131 sleep 0.4 click 720 131 sleep "${PAGES_THREAD_SETTLE:-6}"
shot agent-worker
# The icon buttons on its header row each open a pane beside the thread, and the same click closes it.
for pane in "skills 1359" "events 1387"; do
  set -- $pane
  drive move "$2" 195 sleep 0.3 click "$2" 195 sleep 1.5
  shot "agent-$1"
  drive click "$2" 195 sleep 0.6
done
