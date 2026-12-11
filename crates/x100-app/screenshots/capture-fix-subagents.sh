#!/usr/bin/env bash
# "Fix subagents" at the model picker's bottom left, in the real window, on an X display the caller
# names and owns, such as a private Xvfb: x100d on the fake clock with chat-pick.toml, beside this
# script, and x100-app, captured with xwd. The builder starts a project from the app on Auto and
# opens the picker, where the checkbox is off and disabled; picks fake-cheap, which enables it;
# ticks it; and sends, so the daemon keeps the pick with every other agent fixed to its model.
# Each step waits on the daemon, read through the terminal interface's commands, or on a settled
# screen, and each hover on its explanation being drawn.
# Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first.
# Coordinates assume the app's 1400x900 window at the screen's top left, with no window manager.
# Where llvmpipe's Vulkan draws nothing on Xvfb (an agent's sandbox), set
# VK_ICD_FILENAMES=/nonexistent.json so the app draws with OpenGL instead.
#
# Usage: capture-fix-subagents.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
[[ ${1:-} == :* ]] || { echo "usage: capture-fix-subagents.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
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
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
within 120 "the daemon's socket" test -S "$sock"
python3 -I "$here/run-uncontained.py" "$sock"
x100() { "$bin/x100" --socket "$sock" "$@"; }

RUST_LOG=info "$bin/x100-app" --socket "$sock" >>"$work/app.log" 2>&1 &
app=$!
app_shown

# The builder starts the project on Auto.
create_from_picker "Farm"
request_spec "$work/projects/farm"
has_project() { [[ -n $(x100 projects) ]]; }
within 120 "the project" has_project
settled
click 700 420
drive type "Set up the farm." key Return
project=$(x100 projects | head -1 | cut -f1)
x100 chat --project "$project" -f --until "Set up." --timeout 30 >/dev/null
# Where the picker's button, its checkbox and the Fake Cheap row are drawn.
picker=(535 861) fix=(230 773) cheap=(290 625)
grown() {
  grab now
  (($(cmp -l "$work/still.xwd" "$work/now.xwd" | wc -l) >= caret))
}
hover_fix() {
  drive move 380 700
  settled
  grab still
  drive move "${fix[@]}"
  within 40 "the checkbox's explanation" grown
}
# The picker opens on Auto: the checkbox is off and cannot be ticked.
settled
click "${picker[@]}"
click "${fix[@]}"
hover_fix
shot fix-subagents-auto
# A model picked, the checkbox ticked, the pointer resting on it for its explanation.
click "${cheap[@]}"
click "${fix[@]}"
hover_fix
shot fix-subagents-on
# Sent with a message, the pick is the daemon's, and the Log says every other agent is fixed to it.
click "${picker[@]}"
click 380 820
drive type "ping one" key Return
x100 chat --project "$project" -f --until "Pong." --timeout 30 >/dev/null
shot fix-subagents-sent
x100 log --project "$project" --all | grep -E "Picked|fixed to the chat pick" >"$out/fix-subagents-log.txt" || true
cat "$out/fix-subagents-log.txt"
