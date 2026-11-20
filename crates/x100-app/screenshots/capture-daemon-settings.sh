#!/usr/bin/env bash
# Settings for every project in the real window: x100d on the fake clock with the Fernleaf script
# and no project, x100-app on an X11 display, driven through the X server (xtest.py) and captured
# with xwd. The page opens from the foot of the sidebar; a value it cannot read is refused beside
# its field; 600s is taken and shown as the daemon holds it, 10m; and running without a sandbox
# asks before it turns on. It only takes the pictures: the daemon's side of each step is checked
# by `tests/daemon_settings.rs`. Builds nothing: run
# `cargo build -p x100d -p x100-app --bins` first. Coordinates assume the app's 1400x900 window.
#
# The machine's own display is shared with the builder and with other agents, whose windows a
# click could land in, so by default this starts a private Xvfb and stops it at the end.
#
# Usage: capture-daemon-settings.sh [OUT_DIR] [DISPLAY]
#   OUT_DIR   where the PNGs go (default: this directory)
#   DISPLAY   an X display to use; with none given a private Xvfb is started on a free number
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
out=${1:-$here}
bin=$root/target/debug
# Short, since the daemon's socket path must fit in a Unix socket's 108 bytes.
work=$(mktemp -d /tmp/x100-ds.XXXX)
daemon= app= xvfb=

stop() {
  # Only the processes this script started.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  [[ -n $xvfb ]] && kill "$xvfb" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

if [[ -n ${2:-} ]]; then
  export DISPLAY=$2
else
  n=91
  while [[ -e /tmp/.X11-unix/X$n || -e /tmp/.X$n-lock ]]; do n=$((n + 1)); done
  Xvfb ":$n" -screen 0 1600x1000x24 -nolisten tcp >"$work/xvfb.log" 2>&1 &
  xvfb=$!
  export DISPLAY=:$n
  until xwininfo -root >/dev/null 2>&1; do sleep 0.2; done
  # Another agent's server on that number would take our clicks: stop if this one did not start.
  if grep -q "Server is already active" "$work/xvfb.log" || ! kill -0 "$xvfb" 2>/dev/null; then
    echo "display :$n is someone else's" >&2
    exit 1
  fi
fi

"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$root/crates/x100-orch/tests/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done

RUST_LOG=info "$bin/x100-app" --socket "$work/data/x100d.sock" >"$work/app.log" 2>&1 &
app=$!

window() {
  for w in $(xwininfo -root -tree | grep '"x100' | awk '{print $1}'); do
    if [[ $(xprop -id "$w" _NET_WM_PID | awk '{print $3}') == "$app" ]]; then echo "$w"; fi
  done
}
until [[ -n $(window) ]]; do sleep 0.2; done
sleep 6
id=$(window)
drive() { python3 -I "$here/xtest.py" "$id" "$@"; }
shot() {
  xwd -id "$id" -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}
erase="key End key BackSpace key BackSpace key BackSpace key BackSpace key BackSpace key BackSpace"

# No project yet: "Settings for every project" at the foot of the sidebar opens the page.
drive click 60 858 sleep 1.5
shot daemon-settings
# The stall timeout's field: a value the app cannot read is refused beside it, and nothing is sent.
stall=(1050 388) set=(1132 388)
drive click "${stall[@]}" sleep 0.3 $erase type soon click "${set[@]}" sleep 1.5
shot daemon-settings-refused
# 600s is taken, and the field and the row say it as the daemon holds it, 10m, with Default beside.
drive click "${stall[@]}" sleep 0.3 $erase type 600s click "${set[@]}" sleep 2
shot daemon-settings-set
# At the foot of the page: running without a sandbox asks before it turns on.
drive scroll 700 500 40 sleep 1
shot daemon-settings-end
drive click 1140 559 sleep 1
shot daemon-settings-unsafe
