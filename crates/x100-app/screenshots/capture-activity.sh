#!/usr/bin/env bash
# The project lead's steps in its chat, in the real window, on an X display the caller names and owns,
# such as a private Xvfb: x100d on the fake clock with activity.toml, beside this script, and
# x100-app, driven through that X server (xtest.py), recorded with ffmpeg as activity.gif and
# captured with xwd. The project lead runs a command, runs
# one that fails, and writes 32 notes a little apart. The chat folds each run of steps into one row.
# The recording opens the notes' row while they arrive, so the chat follows the newest
# (activity-following), scrolls up in it (activity-scrolled-up), opens the row with the failed
# command and the failed step in it, which says why (activity-failed-open), and folds the notes' row
# again (activity-folded). Each step waits on the notes on disk or on a settled screen. Builds
# nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume the
# app's 1400x900 window at the screen's top left, with no window manager. Where llvmpipe's Vulkan
# draws nothing on Xvfb (an agent's sandbox, 2026-11-28), set VK_ICD_FILENAMES=/nonexistent.json so
# the app draws with OpenGL instead.
#
# Usage: capture-activity.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
[[ ${1:-} == :* ]] || { echo "usage: capture-activity.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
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
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
within 120 "the daemon's socket" test -S "$work/data/x100d.sock"
python3 -I "$here/run-uncontained.py" "$work/data/x100d.sock"
x100() { "$bin/x100" --socket "$work/data/x100d.sock" "$@"; }

RUST_LOG=info "$bin/x100-app" --socket "$work/data/x100d.sock" >"$work/app.log" 2>&1 &
app=$!
app_shown

ffmpeg -loglevel error -y -f x11grab -video_size 1400x900 -framerate 10 -i "$DISPLAY+0,0" \
  -pix_fmt yuv420p "$work/activity.mp4" </dev/null &
recorder=$!
# The builder asks; the project lead starts its long turn.
create_from_picker "Review"
request_spec "$work/projects/review"
has_project() { [[ -n $(x100 projects) ]]; }
within 120 "the project" has_project
settled
click 700 420
drive type "Review the turns." key Return
noted() { compgen -G "$work/projects/review/.x100/worktrees/*/notes/turn-$1.md" >/dev/null; }
within 240 "the first note" noted 1
settled
# The notes' row, the last above the composer, opens while they arrive and follows the newest.
click 256 770
within 240 "the last note" noted 32
shot activity-following
# Scrolled up, it stays put and offers the way back to the foot.
drive scroll 380 400 -15
shot activity-scrolled-up
# The row with the failed command opens, and its failed step says why.
click 330 195
settled
drive move 400 253
settled
click 578 253
shot activity-failed-open
# The notes' row folds again from its own line.
click 256 470
shot activity-folded

kill -INT "$recorder"
wait "$recorder" 2>/dev/null || true
recorder=
ffmpeg -loglevel error -y -i "$work/activity.mp4" \
  -vf "crop=600:900:0:0,fps=4,scale=480:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=32:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle" \
  "$out/activity.gif"
echo "captured $out/activity.gif"
