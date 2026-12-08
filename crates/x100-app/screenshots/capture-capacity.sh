#!/usr/bin/env bash
# The Budget tab with a login's window nearly spent and work queued, in the real window: x100d on
# the fake clock with x100d's capacity script, x100-app on an X11 display, captured with xwd.
# Builds nothing: run `cargo build -p x100d -p x100-app --bins` first. Coordinates assume the
# app's 1400x900 window, as capture.sh does.
#
# The machine's own display is shared with the builder and with other agents, whose windows a
# click could land in, so by default this starts a private Xvfb and stops it at the end.
#
# Usage: capture-capacity.sh [OUT_DIR] [DISPLAY]
#   OUT_DIR   where the PNG goes (default: this directory)
#   DISPLAY   an X display to use; with none given a private Xvfb is started on a free number
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
out=${1:-$here}
bin=$root/target/debug
work=$(mktemp -d)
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
fi

mkdir -p "$work/scripts"
cp "$root/crates/x100d/tests/scripts/capacity.toml" "$work/scripts/"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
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

# The first message sets the project up; the project lead forms Dev, Dev hands out four tasks, the first
# worker reports the 5-hour window at 96 percent, and the other three are queued.
create_from_picker "Shop"
drive click 785 470 sleep 0.5 type "Start: go" key Return sleep 12
drive click 848 21 sleep 7
shot budget-capacity
