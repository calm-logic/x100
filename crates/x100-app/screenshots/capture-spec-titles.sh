#!/usr/bin/env bash
# The Specs tab's titles in the real window, on an X display the caller names and owns, such as a
# private Xvfb: x100d on the fake clock with spec-titles.toml, beside this script, and x100-app,
# driven through that X server (xtest.py), recorded with ffmpeg as spec-titles.gif and captured
# with xwd. The project lead's first turn writes the BRD as Markdown, with the lines BRD-1 and BRD-2, then
# curates BRD-4 and BRD-9. Open Specs and select BRD-4 to see its title, linked summary and
# comments posted using both forms of its ID. Builds nothing: run
# `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume the app's
# 1400x900 window at the screen's top left, with no window manager. The window draws with OpenGL:
# VK_ICD_FILENAMES points nowhere, so wgpu's Vulkan adapter (which draws nothing on Xvfb) is not
# found and the GL one is used.
#
# Usage: capture-spec-titles.sh DISPLAY [OUT_DIR]   (e.g. :97; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-spec-titles.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
export VK_ICD_FILENAMES=/nonexistent.json
out=${2:-$here}
mkdir -p "$out"
out=$(cd "$out" && pwd)
bin=$root/target/debug
# Short, so the daemon's socket path stays well under the 108 characters a socket may have.
work=$(mktemp -d /tmp/x100-spec-titles.XXXXXX)
export XDG_RUNTIME_DIR=$work/runtime
mkdir -m 700 "$XDG_RUNTIME_DIR"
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
cp "$here/spec-titles.toml" "$work/scripts/fake.toml"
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

# The builder asks; the project lead writes the BRD and the curated item in its first turn.
create_from_picker "Shop"
drive click 700 420 sleep 0.5 type "Show the specs." sleep 0.4 key Return
for _ in $(seq 60); do [[ -n $(x100 projects) ]] && break; sleep 0.5; done
[[ -n $(x100 projects) ]] || { echo "capture-spec-titles: the message made no project" >&2; exit 1; }
# The project lead's writes land a moment after the project: the window holds still while they do.
sleep 6
shot spec-titles-tabs

# The Specs tab is the second in the tab bar; its label is centred at 699, 24 in spec-titles-tabs.png.
SPECS_X=699
SPECS_Y=24
ffmpeg -loglevel error -y -f x11grab -video_size 1400x900 -framerate 10 -i "$DISPLAY+0,0" \
  -pix_fmt yuv420p "$work/spec-titles.mp4" </dev/null &
recorder=$!
drive click "$SPECS_X" "$SPECS_Y"
sleep 2
shot spec-titles-specs
drive click 744 379 sleep 1
shot spec-titles-thread
sleep 2

kill -INT "$recorder"
wait "$recorder" 2>/dev/null || true
recorder=
ffmpeg -loglevel error -y -i "$work/spec-titles.mp4" \
  -vf "fps=4,scale=700:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=64:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle" \
  "$out/spec-titles.gif"
echo "captured $out/spec-titles.gif"
