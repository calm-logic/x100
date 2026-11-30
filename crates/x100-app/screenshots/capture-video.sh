#!/usr/bin/env bash
# The full-screen evidence viewer playing an uploaded video through ffmpeg, in the real window, on
# an X display the caller names and owns, such as a private Xvfb. It is capture-viewer.sh with the
# clip seeded (tests/fixtures/clip.mp4, 2 seconds at 10 frames a second) and a walk that plays it:
# the clip's name opens the viewer, Space plays and pauses, a period steps one frame on, and Escape
# closes it. ffmpeg must be on the PATH, as the app finds it there. Builds nothing.
#
# Usage: capture-video.sh DISPLAY [OUT_DIR]   (e.g. :96)
#
# The full-screen evidence viewer in the real window, on an X display the caller names and owns,
# such as a private Xvfb: x100d on the fake clock with roadmap.toml, beside this script, a shop
# project with a planned task, and the task's evidence seeded by `seed_viewer` (a recording and a
# run log). The app opens the task's thread, the recording's card opens the viewer, the arrow keys
# step through the thread's files and stop at each end, Space plays the GIF and pauses it, and
# Escape closes the viewer. The window and the
# display are recorded with ffmpeg to viewer.gif; stills are taken with xwd. Builds nothing: run
# `cargo build -p x100d -p x100-app -p x100-tui --bins` and `cargo build -p x100-app --example
# seed_viewer` first. Coordinates assume the app's 1400x900 window at the screen's top left, with
# no window manager.
#
# Usage: capture-viewer.sh DISPLAY [OUT_DIR]   (e.g. :96; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-viewer.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=$root/target/debug
# Short, so the daemon's socket path stays well under the 108 characters a socket may have.
work=$(mktemp -d /tmp/x100-viewer.XXXXXX)
mkdir -m 700 "$work/runtime"
export XDG_RUNTIME_DIR=$work/runtime VK_ICD_FILENAMES=/nonexistent.json
daemon= app= ffm=

stop() {
  # Only the processes this script started.
  for pid in "$ffm" "$app" "$daemon"; do
    [[ -n $pid ]] && kill "$pid" 2>/dev/null || true
  done
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts"
cp "$here/roadmap.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done
x100() { "$bin/x100" --socket "$work/data/x100d.sock" "$@"; }
fail() { echo "capture-viewer: $*" >&2; exit 1; }
# The id of the task titled $2 in project $1, once its status is $3.
task() {
  for _ in $(seq 240); do
    found=$(x100 tasks --project "$1" | awk -F'\t' -v t="$2" -v s="$3" '$4 == t && $2 == s { print $1 }')
    [[ -n $found ]] && { echo "$found"; return 0; }
    sleep 0.5
  done
  fail "no task \"$2\" in $1: $(x100 tasks --project "$1")"
}

shop=$(x100 new "Launch the Fernleaf shop")
planned=$(task "$shop" "Add a newsletter link" NewIdea)
# The recording and the run log, attached to the planned task's thread as evidence.
"$bin/examples/seed_viewer" "$work/data/x100d.sock" "$shop" "$planned" "$root/docs/media/tabs.gif" "$root/crates/x100-app/tests/fixtures/clip.mp4" >/dev/null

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
# The window needs about 7 seconds after it appears before input lands, and the opening ball is
# a window of the app's too, so the main window is picked once the ball has closed.
sleep 9
until [[ -n $(window) ]]; do sleep 0.2; done
id=$(window)
drive() { python3 -I "$here/xtest.py" "$id" "$@"; }
shot() {
  xwd -id "$id" -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}

# The recording of the whole walk, from the window's first frame.
ffmpeg -loglevel error -y -f x11grab -framerate 10 -video_size 1400x900 -i "$DISPLAY" "$work/walk.mkv" &
ffm=$!
sleep 1

# The shop's Tasks tab, then the planned task's thread beside the tree.
drive click 85 110 sleep 1
drive click 741 23 sleep 1
drive click 735 207 sleep 2
shot video-thread
# The clip's name line opens the viewer on the clip, which starts paused on its first frame.
drive click ${CLIP_X:-1290} ${CLIP_Y:-239} sleep 3
shot video-open
# Space plays the clip for a while; Space again pauses it, and the period key steps one frame on.
drive key space sleep 0.6
shot video-playing
drive key space sleep 1
drive key period sleep 1
shot video-frame
# Escape closes the viewer.
drive key Escape sleep 2
shot video-closed

kill -INT "$ffm"
wait "$ffm" 2>/dev/null || true
ffm=
ffmpeg -loglevel error -y -i "$work/walk.mkv" -vf "fps=8,scale=960:-1:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse" "$out/video.gif"
echo "captured $out/video.gif"
