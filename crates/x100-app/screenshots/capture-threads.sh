#!/usr/bin/env bash
# An agent's thread in the real window, on an X display the caller names and owns, such as a
# private Xvfb: x100d on the fake clock playing threads.toml, beside this script, and x100-app,
# captured with xwd. The builder starts a project from the app; the project lead thinks, starts a
# subagent, runs a command, writes a file and reports. The Agents tab then shows the project lead's
# run beside its chat: work folded into summary rows, among them the thinking, and the subagent as a
# card. The shots: the run's thread (threads-thread), its first fold and summary row opened to the thinking
# (threads-thinking), the subagent's own thread opened from its card, with the way back
# (threads-subagent), and, back on the run, the work row opened to its command and file
# (threads-work). Each step waits on the daemon, read through the terminal interface's commands, and
# each shot on a settled screen.
# Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first.
# Coordinates assume the app's 1400x900 window at the screen's top left, with no window manager.
# Where llvmpipe's Vulkan draws nothing on Xvfb (an agent's sandbox), set
# VK_ICD_FILENAMES=/nonexistent.json so the app draws with OpenGL instead.
#
# Usage: capture-threads.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
[[ ${1:-} == :* ]] || { echo "usage: capture-threads.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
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
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
within 120 "the daemon's socket" test -S "$sock"
x100() { "$bin/x100" --socket "$sock" "$@"; }
# Where no sandbox can be made, no connection would start without this.
python3 -I "$here/run-uncontained.py" "$sock"

RUST_LOG=info "$bin/x100-app" --socket "$sock" >>"$work/app.log" 2>&1 &
app=$!
app_shown

# The builder starts the project with the brief.
create_from_picker "Lookups"
listed() { [[ -n $(x100 projects) ]]; }
within 120 "the project" listed
project=$(x100 projects | head -1 | cut -f1)
request_spec "$work/projects/lookups"
settled
click 700 420
drive type "Compare the two lookups." key Return
x100 log --project "$project" --all -f --until "Reported on" --timeout 150 >/dev/null
click 655 68
shot threads-thread
click 990 532
click 990 532
click 1140 532
shot threads-thinking
click 990 418
click 1036 653
shot threads-subagent
click 903 106
click 940 720
shot threads-work
