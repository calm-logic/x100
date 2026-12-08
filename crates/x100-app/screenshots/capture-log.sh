#!/usr/bin/env bash
# Native Compact, housekeeping and audit selectors on a private display supplied by the caller.
# Uses the normal roadmap fake-harness scenario. Build binaries first; X100_BIN may name them.
# Usage: capture-log.sh DISPLAY OUT_DIR
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-viewer.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=${X100_BIN:-$root/target/debug}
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

shop=$(x100 new --name "Fernleaf")
request_spec "$work/projects/fernleaf"
x100 send --project "$shop" "Launch the Fernleaf shop" >/dev/null
planned=$(task "$shop" "Add a newsletter link" NewIdea)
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

# Open the project's Log, then include housekeeping and every audit event, and return to Compact.
drive click 85 110 sleep 1
drive click 875 23 sleep 2
shot log-compact
drive click 670 62 sleep 1
shot log-housekeeping
drive click 730 98 sleep 1
shot log-audit
drive click 730 98 sleep 1
drive click 670 62 sleep 1
shot log-return
kill -INT "$ffm"
wait "$ffm" 2>/dev/null || true
ffm=
ffmpeg -loglevel error -y -i "$work/walk.mkv" -vf "fps=8,scale=960:-1:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse" "$out/log.gif"
