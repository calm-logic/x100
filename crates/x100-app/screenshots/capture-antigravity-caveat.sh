#!/usr/bin/env bash
# The caveat on an Antigravity login's line in a project's Settings (PRD-87): its search_web and
# Google's URL reading fetch any address the model names, outside x100's sight. x100d on the fake
# clock with activity.toml, beside this script, makes a project from the builder's first message;
# an Antigravity login is connected through the protocol (connect_login.py), as Settings does once
# its folder picker has a folder, since no picker opens on an Xvfb. Recorded as
# antigravity-caveat.gif and captured with xwd. Builds nothing: run
# `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume the app's
# 1400x900 window at the screen's top left, with no window manager. Where llvmpipe's Vulkan draws
# nothing on Xvfb, set VK_ICD_FILENAMES=/nonexistent.json so the app draws with OpenGL.
#
# Usage: capture-antigravity-caveat.sh DISPLAY [OUT_DIR]   (e.g. :93)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-antigravity-caveat.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=$root/target/debug
work=$(mktemp -d /tmp/x100-agy.XXXXXX)
daemon= app= recorder=

stop() {
  # Only the processes this script started.
  [[ -n $recorder ]] && kill -INT "$recorder" 2>/dev/null || true
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts" "$work/agy-login"
cp "$here/activity.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done
x100() { "$bin/x100" --socket "$work/data/x100d.sock" "$@"; }
python3 -I "$here/connect_login.py" "$work/data/x100d.sock" antigravity "$work/agy-login" "Personal"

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
  -pix_fmt yuv420p "$work/caveat.mp4" </dev/null &
recorder=$!
# The builder's first message makes the project.
drive click 700 420 sleep 0.5 type "Review the turns." sleep 0.4 key Return
for _ in $(seq 60); do [[ -n $(x100 projects) ]] && break; sleep 0.5; done
[[ -n $(x100 projects) ]] || { echo "capture: the message made no project" >&2; exit 1; }
sleep 2
# Its Settings, scrolled to the harnesses it may use.
drive click 1030 24 sleep 2
drive scroll 1000 500 8 sleep 1.5
shot antigravity-harnesses
# Each line's help, hovered: the fake harness's says what it runs, the Antigravity login's what
# Google runs. The two lines come in the order of their ids, which differ from run to run, so
# both help marks' places are hovered on both lines.
n=0
for y in 338 376; do
  for x in 726 787; do
    n=$((n + 1))
    drive move $((x - 6)) $((y - 3)) sleep 0.2 move "$x" "$y" sleep 2.5
    shot "antigravity-help-$n"
  done
done
drive move 1000 860 sleep 1

kill -INT "$recorder"
wait "$recorder" 2>/dev/null || true
recorder=
ffmpeg -loglevel error -y -i "$work/caveat.mp4" \
  -vf "fps=3,scale=800:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=48:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle" \
  "$out/antigravity-caveat.gif"
echo "captured $out/antigravity-caveat.gif"
