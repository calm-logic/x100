#!/usr/bin/env bash
# The chief's live activity list in the real window, on an X display the caller names and owns,
# such as a private Xvfb: x100d on the fake clock with activity.toml, beside this script, and
# x100-app, driven through that X server (xtest.py), recorded with ffmpeg as activity.gif and
# captured with xwd. The chief runs a command described as "Run turns analysis script", which
# reads its verb once, runs one that fails, and writes notes past the 25 steps the list shows. The
# recording opens the list, scrolls up in it while steps arrive, hovers the failed step and opens
# it, scrolls back to the foot and folds the list from the button there. Builds nothing: run
# `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume the app's
# 1400x900 window at the screen's top left, with no window manager. Where llvmpipe's Vulkan draws
# nothing on Xvfb (an agent's sandbox, 2026-11-28), set VK_ICD_FILENAMES=/nonexistent.json so the
# app draws with OpenGL instead.
#
# Usage: capture-activity.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-activity.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=$root/target/debug
# Short, so the daemon's socket path stays well under the 108 characters a socket may have.
work=$(mktemp -d /tmp/x100-activity.XXXXXX)
daemon= app= recorder=

stop() {
  # Only the processes this script started.
  [[ -n $recorder ]] && kill -INT "$recorder" 2>/dev/null || true
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts"
cp "$here/activity.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done
x100() { "$bin/x100" --socket "$work/data/x100d.sock" "$@"; }

RUST_LOG=info "$bin/x100-app" --socket "$work/data/x100d.sock" >"$work/app.log" 2>&1 &
app=$!

window() {
  for w in $(xwininfo -root -tree | grep '"x100' | awk '{print $1}'); do
    if [[ $(xprop -id "$w" _NET_WM_PID | awk '{print $3}') == "$app" ]] &&
      xwininfo -id "$w" | grep -q IsViewable; then
      echo "$w"
      return
    fi
  done
}
until [[ -n $(window) ]]; do sleep 0.2; done
# The opening's ball has a window of its own, gone once the main window is up, and the window
# takes a moment more to connect and show the box to write in.
sleep 7
id=$(window)
drive() { python3 -I "$here/xtest.py" "$id" "$@"; }
shot() {
  xwd -id "$id" -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}

ffmpeg -loglevel error -y -f x11grab -video_size 1400x900 -framerate 10 -i "$DISPLAY+0,0" \
  -pix_fmt yuv420p "$work/activity.mp4" </dev/null &
recorder=$!
# The builder asks; the chief starts its long turn.
drive click 700 420 sleep 0.5 type "Review the turns." sleep 0.4 key Return
for _ in $(seq 60); do [[ -n $(x100 projects) ]] && break; sleep 0.5; done
[[ -n $(x100 projects) ]] || { echo "capture-activity: the message made no project" >&2; exit 1; }
# The live block's one line opens the list; it grows past 25 steps and follows the newest.
sleep 1.5
drive click 230 758
sleep 7
shot activity-following
# Scrolled up in the list, it stays put while steps arrive.
drive scroll 380 400 -15
sleep 3
shot activity-scrolled-up
# A non-final row expands below itself without shifting its viewport position, then closes back.
drive click 262 398
sleep 1.5
shot activity-nonfinal-open
drive click 262 398
sleep 1.5
shot activity-nonfinal-collapsed
# Hovering the failed step says why it failed; clicking it shows the error first.
drive move 262 230
sleep 1.5
shot activity-failed-hover
drive click 262 230
sleep 1.5
shot activity-failed-open
drive click 262 230
# Back at the foot, the button under the last step folds the list to its one line.
drive scroll 380 400 30
sleep 1.5
# The latest row may move up to reveal its detail, then returns to the foot on collapse.
drive click 262 734
sleep 1.5
shot activity-latest-open
drive click 262 734
sleep 1.5
shot activity-latest-collapsed
drive move 197 757
sleep 1.5
shot activity-fold-button
drive click 197 757
sleep 2
shot activity-folded

kill -INT "$recorder"
wait "$recorder" 2>/dev/null || true
recorder=
ffmpeg -loglevel error -y -i "$work/activity.mp4" \
  -vf "crop=600:900:0:0,fps=4,scale=480:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=32:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle" \
  "$out/activity.gif"
echo "captured $out/activity.gif"
