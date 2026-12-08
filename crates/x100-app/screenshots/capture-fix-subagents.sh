#!/usr/bin/env bash
# "Fix subagents" at the model picker's bottom left, in the real window, on an X display the caller
# names and owns, such as a private Xvfb: x100d on the fake clock with chat-pick.toml, beside this
# script, and x100-app, captured with xwd. The builder starts a project from the app on Auto and
# opens the picker, where the checkbox is off and disabled; picks fake-cheap, which enables it;
# ticks it; and sends, so the daemon keeps the pick with every other agent fixed to its model.
# Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first.
# Coordinates assume the app's 1400x900 window at the screen's top left, with no window manager.
# Where llvmpipe's Vulkan draws nothing on Xvfb (an agent's sandbox), set
# VK_ICD_FILENAMES=/nonexistent.json so the app draws with OpenGL instead.
#
# Usage: capture-fix-subagents.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-fix-subagents.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=$root/target/debug
work=$(mktemp -d /tmp/x100-fix.XXXXXX)
daemon= app=

stop() {
  # Only the processes this script started.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts"
cp "$here/chat-pick.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
until [[ -S $sock ]]; do sleep 0.2; done
x100() { "$bin/x100" --socket "$sock" "$@"; }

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

# The builder starts the project on Auto.
create_from_picker "Farm"
request_spec "$work/projects/farm"
drive click 700 420 sleep 0.5 type "Set up the farm." sleep 0.4 key Return
for _ in $(seq 60); do [[ -n $(x100 projects) ]] && break; sleep 0.5; done
project=$(x100 projects | head -1 | cut -f1)
[[ -n $project ]] || { echo "capture-fix-subagents: the message made no project" >&2; exit 1; }
x100 chat --project "$project" --until "Set up." --timeout 30 >/dev/null
sleep 2
# Where the picker's button, its checkbox and the Fake Cheap row are drawn.
picker=(535 861) fix=(230 773) cheap=(290 625)
# The picker opens on Auto: the checkbox is off and cannot be ticked.
drive click "${picker[@]}" sleep 1.5
drive click "${fix[@]}" sleep 0.5 move "${fix[@]}" sleep 1.5
shot fix-subagents-auto
# A model picked, the checkbox ticked, the pointer resting on it for its explanation.
drive click "${cheap[@]}" sleep 0.8 click "${fix[@]}" sleep 0.3 move "${fix[@]}" sleep 1.5
shot fix-subagents-on
# Sent with a message, the pick is the daemon's, and the Log says every other agent is fixed to it.
drive click "${picker[@]}" sleep 0.8 click 380 820 sleep 0.4 type "ping one" sleep 0.4 key Return
x100 chat --project "$project" --until "Pong." --timeout 30 >/dev/null
sleep 2
shot fix-subagents-sent
x100 log --project "$project" --all | grep -E "Picked|fixed to the chat pick" >"$out/fix-subagents-log.txt" || true
cat "$out/fix-subagents-log.txt"
