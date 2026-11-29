#!/usr/bin/env bash
# What a task is (PRD-90), in the real window, on an X display the caller names and owns, such as
# a private Xvfb: x100d on the fake clock with levels.toml, beside this script, and x100-app,
# driven through that X server (xtest.py), recorded with ffmpeg as levels.gif and captured with
# xwd. The Tasks tab shows each task's own level and what it produces: an epic with a story under
# it, a story at the top, a plain task with a task under it, and a survey that should never have
# been a task. The builder answers in the chat and the chief curates directly: the survey leaves
# the roadmap and Search becomes an epic. Builds nothing: run
# `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume the app's
# 1400x900 window at the screen's top left, with no window manager. Where llvmpipe's Vulkan draws
# nothing on Xvfb (an agent's sandbox, 2026-11-28), set VK_ICD_FILENAMES=/nonexistent.json so the
# app draws with OpenGL instead.
#
# Usage: capture-levels.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-levels.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=$root/target/debug
# Short, so the daemon's socket path stays well under the 108 characters a socket may have.
work=$(mktemp -d /tmp/x100-levels.XXXXXX)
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
cp "$here/levels.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done
x100() { "$bin/x100" --socket "$work/data/x100d.sock" "$@"; }
fail() { echo "capture-levels: $*" >&2; exit 1; }

shop=$(x100 new "Plan the shop")
x100 log --project "$shop" --all -f --until "Chief began waiting for a reply" --timeout 120 >/dev/null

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
sleep 7
id=$(window)
drive() { python3 -I "$here/xtest.py" "$id" "$@"; }
shot() {
  xwd -id "$id" -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}

ffmpeg -loglevel error -y -f x11grab -video_size 1400x900 -framerate 10 -i "$DISPLAY+0,0" \
  -pix_fmt yuv420p "$work/levels.mp4" </dev/null &
recorder=$!
# The Tasks tab: each task's own level and what it produces.
drive click 85 110 sleep 1 click 741 23
sleep 3
shot levels-roadmap
# Search's thread: a story at the top, and what it produces.
drive click 900 260
sleep 3
shot levels-thread
drive click 1371 74
sleep 1
# The builder answers in the chat; the chief discards the survey and re-levels Search itself.
x100 send --project "$shop" "Drop the palette survey; Search will hold several stories." >/dev/null
x100 log --project "$shop" --all -f --until "Done: the survey is discarded" --timeout 120 >/dev/null
sleep 3
shot levels-curated
sleep 1
kill -INT "$recorder"
wait "$recorder" 2>/dev/null || true
recorder=
ffmpeg -loglevel error -y -i "$work/levels.mp4" \
  -vf "fps=5,scale=1000:-1:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse" "$out/levels.gif"
echo "captured $out/levels.gif"
x100 tasks --project "$shop"
