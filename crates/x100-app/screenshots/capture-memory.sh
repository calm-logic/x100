#!/usr/bin/env bash
# An agent's memory as two separate sections in the real window: x100d on the fake clock with
# memory.toml, beside this script, and x100-app on a private display, driven through the X server
# (xtest.py) and captured with xwd and ffmpeg. The worker Scribe has entries in both tiers; its
# page shows Long-term memory (two notes) and Short-term scratchpad (one entry, its bounds and
# expiry), each with a history that has the promotion and the prune.
# Build the binaries first; X100_BIN may name them. Coordinates assume the app's 1400x900 window.
#
# Usage: capture-memory.sh DISPLAY [OUT_DIR]   (default OUT_DIR: this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-memory.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=${X100_BIN:-$root/target/debug}
# Short, so the daemon's socket path stays well under the 108 characters a socket may have.
work=$(mktemp -d /tmp/x100-memory.XXXXXX)
mkdir -m 700 "$work/runtime"
# llvmpipe's Vulkan draws nothing on Xvfb; the OpenGL adapter does.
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
cp "$here/memory.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done
x100() { "$bin/x100" --socket "$work/data/x100d.sock" "$@"; }
fail() { echo "capture-memory: $*" >&2; exit 1; }

shop=$(x100 new --name "Shop" "Remember the shop.")
# The team has done its work once the promotion is in the log. The log is read whole before it is
# searched, since `grep -q` ending a pipe early fails it under pipefail.
promoted() { local log; log=$(x100 log --project "$shop" 2>/dev/null) && [[ $log == *"Promoted scratchpad entry"* ]]; }
for _ in $(seq 240); do
  promoted && break
  sleep 0.5
done
promoted || fail "no promotion in the log"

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
# The window needs about 7 seconds after it appears before input lands.
sleep 9
until [[ -n $(window) ]]; do sleep 0.2; done
id=$(window)
drive() { python3 -I "$here/xtest.py" "$id" "$@"; }
shot() {
  xwd -id "$id" -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}

drive click 85 110 sleep 2
shot memory-project
drive click 1000 564 sleep 2
shot memory-tech
drive click 1000 590 sleep 2
shot memory-scribe
# The recording of the whole walk, from the page's first frame.
ffmpeg -loglevel error -y -f x11grab -framerate 10 -video_size 1400x900 -i "$DISPLAY" "$work/walk.mkv" &
ffm=$!
sleep 1

# The sections are under the agent's output, folded until opened. Open the notes and read down
# through them, then the same for the scratchpad, scrolling a few notches at a time.
drive click 700 777 sleep 2
shot memory-long-term
drive scroll 1000 840 3 sleep 2
shot memory-long-term-history
# At the foot of the page the scratchpad's row is just under the notes' history.
drive scroll 1000 840 3 sleep 1 click 700 792 sleep 2
shot memory-scratchpad-opened
drive scroll 1000 840 3 sleep 2
shot memory-scratchpad
drive scroll 1000 840 3 sleep 2
shot memory-scratchpad-history
# Back at the top of the sections, fold the notes so both sections' titles and the scratchpad's
# entry are in one frame.
drive scroll 1000 840 -20 sleep 1 click 700 777 sleep 1 scroll 1000 840 2 sleep 2
shot memory-both-sections
sleep 1
kill -INT "$ffm"
wait "$ffm" 2>/dev/null || true
ffm=
ffmpeg -loglevel error -y -i "$work/walk.mkv" -vf "fps=8,scale=960:-1:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse" "$out/memory.gif"
echo "recorded $out/memory.gif"
