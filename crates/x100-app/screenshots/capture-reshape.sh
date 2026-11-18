#!/usr/bin/env bash
# The chief reshaping its team in the real window: x100d with `crates/x100d/tests/scripts/reshape.toml`
# and x100-app, driven through the X server (xtest.py) and captured with xwd. The builder turns on
# "The chief reshapes the team" in Settings, then sets an objective whose score never moves; round 3
# stalls, and the stall's reflection adds a Research lead by itself. Then the setting, the team's
# history with that change and its signal, and the history after Revert. Builds nothing: run
# `cargo build -p x100d -p x100-app --bins` first. Coordinates assume the app's 1400x900 window.
#
# Run it on a display of your own, never the machine's: start `Xvfb :NN -screen 0 1600x1000x24`,
# check it started, and export DISPLAY=:NN first. The script refuses the display if another x100
# window is on it.
#
# Usage: capture-reshape.sh [OUT_DIR]   (default: this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
out=${1:-$here}
bin=$root/target/debug
# Short, so the daemon's socket path stays well under the 108 characters a socket may have.
work=$(mktemp -d /tmp/x100-rsh.XXXXXX)
daemon= app=

stop() {
  # Only the processes this script started.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

if xwininfo -root -tree | grep -q '"x100'; then
  echo "another x100 window is open on $DISPLAY; clicks could land on it" >&2
  exit 2
fi
mkdir -p "$work/scripts"
cp "$root/crates/x100d/tests/scripts/reshape.toml" "$work/scripts/fake.toml"
# The real clock, as the daemon's own test of the climb runs on.
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --seed 7 >"$work/daemon.log" 2>&1 &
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

# The first message; the chief sets the project up as Climb.
drive click 785 470 sleep 0.5 type "SETUP" key Return sleep 10

# Settings, at the foot of the tab: the reflection part, and the team switch turned on.
drive click 1073 21 sleep 1.5 scroll 1000 500 12 sleep 1
drive click "${SWITCH_X:-1360}" "${SWITCH_Y:-585}" sleep 2
shot reshape-settings

# The objective, at the top of Settings: a command whose score never moves, and a round's budget.
drive scroll 1000 400 -12 sleep 1
drive click 1200 416 sleep 0.3 type "echo 5" \
  click 1290 608 sleep 0.3 type "5" click 1359 854 sleep 2
sleep "${SETTLE:-40}"

# Team, History: the chief's change by the setting, with the stall's signal, over the first team.
drive click 633 21 sleep 1.5 click "${HISTORY_X:-1350}" "${HISTORY_Y:-75}" sleep 2
shot reshape-history
# Revert the chief's change, the newest, once Research has finished round 4's work.
drive click "${REVERT_X:-1326}" "${REVERT_Y:-168}" sleep 3
shot reshape-reverted
