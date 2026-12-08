#!/usr/bin/env bash
# An agent's thread in the real window, on an X display the caller names and owns, such as a
# private Xvfb: x100d on the fake clock playing threads.toml, beside this script, and x100-app,
# captured with xwd. The builder starts a project from the app; the project lead thinks, starts a
# subagent, runs a command, writes a file and reports. The Team tab then shows the project lead's
# thread: a thinking row, work folded into summary rows, the subagent as a card, and what x100
# did about the project lead's actions. The shots, of the project lead's first run (the project lead had a second when the
# project was set up): its foot (threads-thread), its top with the thinking row and the start of
# the turn (threads-thinking), the subagent's own thread opened from its card, with the way back
# (threads-subagent), and the work row opened to its calls (threads-work).
# Where the rows of what x100 did fall among the calls varies from one run to the next, and the
# pointer positions are those of the common order: check that each shot shows what its name says.
# Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first.
# Coordinates assume the app's 1400x900 window at the screen's top left, with no window manager.
# Where llvmpipe's Vulkan draws nothing on Xvfb (an agent's sandbox), set
# VK_ICD_FILENAMES=/nonexistent.json so the app draws with OpenGL instead.
#
# Usage: capture-threads.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-threads.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=$root/target/debug
work=$(mktemp -d /tmp/x100-threads.XXXXXX)
daemon= app=

stop() {
  # Only the processes this script started.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts"
cp "$here/threads.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
until [[ -S $sock ]]; do sleep 0.2; done
x100() { "$bin/x100" --socket "$sock" "$@"; }
# Where no sandbox can be made, no connection would start without this.
python3 -I "$here/run-uncontained.py" "$sock"

window() {
  for w in $(xwininfo -root -tree | grep '"x100' | awk '{print $1}'); do
    if [[ $(xprop -id "$w" _NET_WM_PID | awk '{print $3}') == "$app" ]] &&
      xwininfo -id "$w" | grep -q IsViewable; then
      echo "$w"
      return
    fi
  done
}
RUST_LOG=info "$bin/x100-app" --socket "$sock" >>"$work/app.log" 2>&1 &
app=$!
until [[ -n $(window) ]]; do sleep 0.2; done
sleep 7
id=$(window)
drive() { python3 -I "$here/xtest.py" "$id" "$@"; }
shot() {
  xwd -root -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}

# The builder starts the project with the brief.
create_from_picker "Lookups"
request_spec "$work/projects/lookups"
drive click 700 420 sleep 0.5 type "Compare the two lookups." sleep 0.4 key Return
for _ in $(seq 60); do [[ -n $(x100 projects) ]] && break; sleep 0.5; done
project=$(x100 projects | head -1 | cut -f1)
[[ -n $project ]] || { echo "capture-threads: the message made no project" >&2; exit 1; }
x100 chat --project "$project" --until "only id is indexed" --timeout 150 >/dev/null
sleep 3
# The thread has the lower part of the window; the builder drags its divider up to read more of it.
drive move 1000 373 sleep 0.4 down sleep 0.4 move 1000 330 sleep 0.2 move 1000 250 sleep 0.2 move 1000 150 sleep 0.2 move 1000 120 sleep 0.3 up sleep 1
sleep 1
# The project lead's first run, which did the work, is among the earlier ones.
drive move 930 320 sleep 0.5 click 930 320 sleep 1
drive move 700 358 sleep 0.5 click 700 358 sleep 1.5
shot threads-thread
# What is above: the thinking row. Then back to the foot.
drive scroll 1000 520 -5 sleep 1
shot threads-thinking
drive scroll 1000 520 8 sleep 0.8
# The subagent's card opens the subagent's own thread, with the way back.
drive move 1000 430 sleep 0.4 click 1000 430 sleep 1.5
shot threads-subagent
# Back is the run it came from. Its work row opens to the calls. Where the rows of what x100 did fall
# among the calls varies from one run to the next, so the row is clicked where it is in either order:
# a click on a row that does nothing, or on text, does nothing.
drive move 645 359 sleep 0.5 click 645 359 sleep 2
drive move 700 503 sleep 0.4 click 700 503 sleep 1
drive move 700 531 sleep 0.4 click 700 531 sleep 1.5
shot threads-work
