#!/usr/bin/env bash
# Reflection without a button in the real window: x100d on the fake clock with reflection.toml,
# beside this script, and x100-app on the X11 display, driven through the X server (xtest.py) and
# captured with xwd. The builder starts a project and sets an objective whose score never moves, so
# round 1 rises, rounds 2 and 3 do not, and the project lead reflects by itself at each round's end and as
# a stall at round 3. Then the Log's lines for those reflections, the project lead's page with its signals,
# and Settings' reflection switches. Builds nothing: run `cargo build -p x100d -p x100-app --bins`
# first.
# Coordinates assume the app's 1400x900 window.
#
# Usage: capture-climb.sh [OUT_DIR]   (default: this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
out=${1:-$here}
bin=$root/target/debug
# Short, so the daemon's socket path stays well under the 108 characters a socket may have.
work=$(mktemp -d /tmp/x100-refl.XXXXXX)
daemon= app=

stop() {
  # Only the processes this script started.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

# Clicks go to whatever window is under the pointer, so another x100 window, the builder's own or
# another run's, must not be open.
if xwininfo -root -tree | grep -q '"x100'; then
  echo "another x100 window is open; close it first, since clicks could land on it" >&2
  exit 2
fi
mkdir -p "$work/scripts"
cp "$here/reflection.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done

RUST_LOG=info "$bin/x100-app" --socket "$work/data/x100d.sock" >"$work/app.log" 2>&1 &
app=$!

# This run's window, by its process: the builder may have an x100 window of their own open.
window() {
  for w in $(xwininfo -root -tree | grep '"x100' | awk '{print $1}'); do
    if [[ $(xprop -id "$w" _NET_WM_PID | awk '{print $3}') == "$app" ]]; then echo "$w"; fi
  done
}
until [[ -n $(window) ]]; do sleep 0.2; done
sleep 6
id=$(window)
# Stops at once if another x100 window opened meanwhile, so no click lands on it.
drive() {
  if [[ $(xwininfo -root -tree | grep -c '"x100') != 1 ]]; then
    echo "another x100 window opened; stopping so no click lands on it" >&2
    exit 3
  fi
  python3 -I "$here/xtest.py" "$id" "$@"
}
shot() {
  xwd -id "$id" -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}

# The first message; the project lead sets the project up as Climb.
create_from_picker "Climb"
request_spec "$work/projects/climb"
drive click 785 470 sleep 0.5 type "Climb" key shift+Return type "Raise the number in score.txt." key Return sleep 14

# Settings: the Objective part. A command whose score never moves, and a round's budget; Set is
# below the eval's network switch, which stays off.
drive click 1073 21 sleep 1.5
drive click 1200 416 sleep 0.3 type "echo 5" \
  click 1290 608 sleep 0.3 type "5" click 1359 854 sleep 2
sleep "${SETTLE:-45}"

# The project lead's page: its output, and under it the Signals part, opened. That part's row is the
# window's last, so it is found from the window's height, which WSLg does not always keep.
height=$(xwininfo -id "$id" | awk '/Height:/ {print $2}')
drive click 633 21 sleep 1.5 click 1030 553 sleep 2 click 660 $((height - 22)) sleep 1.5
shot reflection-project-lead
# The Log, newest first: the stall's reflection started and ended, then two rows further on.
drive click 901 21 sleep 1.5
shot reflection-log
drive scroll 1000 500 2 sleep 1
shot reflection-log-started
drive click 740 21 sleep 1.5
shot reflection-tasks
# Settings' reflection part, at the foot of the tab.
drive click 1073 21 sleep 1.5 scroll 1000 500 9 sleep 1
shot reflection-settings
