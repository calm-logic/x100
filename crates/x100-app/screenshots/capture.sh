#!/usr/bin/env bash
# The real-window check: x100d on the fake clock with the Fernleaf script, x100-app on the X11
# display, driven through the X server (xtest.py) and captured with xwd. Builds nothing: run
# `cargo build -p x100d -p x100-app --bins` first. Coordinates assume the app's 1400x900 window.
# Under WSL only: files are added through Windows' file dialog, driven by dialog.ps1.
#
# Usage: capture.sh [OUT_DIR] [--picker-only]
# For just the project picker, run on a private Xvfb display.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
out=${1:-$here}
picker_only=${2:-}
mkdir -p "$out"
bin=$root/target/debug
work=$(mktemp -d)
daemon= app=
export X100_NO_KEYCHAIN=1 X100_GH=/nonexistent/x100-test/gh X100_GLAB=/nonexistent/x100-test/glab
export X100_DOCKER=/nonexistent/x100-test/docker

dialog() { powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$(wslpath -w "$here/dialog.ps1")" "$@" | tr -d '\r'; }

stop() {
  # Only the processes this script started, and never a file dialog left open on the desktop.
  if [[ $picker_only != --picker-only ]]; then dialog -Action close >/dev/null 2>&1 || true; fi
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$root/crates/x100-orch/tests/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done

RUST_LOG=info "$bin/x100-app" --socket "$work/data/x100d.sock" >"$work/app.log" 2>&1 &
app=$!

# This run's window, by its process: the builder may have an x100 window of their own open.
window() {
  for w in $(xwininfo -root -tree | grep '"x100' | awk '{print $1}'); do
    if [[ $(xprop -id "$w" _NET_WM_PID | awk '{print $3}') == "$app" ]]; then echo "$w"; fi
  done
}
until [[ -n $(window) ]] && grep -q "the main window shown" "$work/app.log"; do
  kill -0 "$app" || exit 1
  sleep 0.2
done
sleep 3
id=$(window)
drive() { python3 -I "$here/xtest.py" "$id" "$@"; }
shot() {
  xwd -id "$id" -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}

# Capture both source lists, then create a named project before chatting.
shot project-sources
drive click 530 534 sleep 3
shot project-providers
[[ $picker_only == --picker-only ]] && exit 0
# Files to attach: a picture and a note.
ffmpeg -loglevel error -f lavfi -i "color=c=0x2fd27a:s=160x120" -vf "drawbox=x=40:y=30:w=80:h=60:color=0x14532d:t=fill" \
  -frames:v 1 "$work/sketch.png"
printf '# Notes\nForest greens, maybe.\n' >"$work/notes.md"

drive key BackSpace key Return type "Fernleaf" key Return sleep 2
brief_spec "$work/projects/fernleaf"
drive click 380 759 type "hi" key Return sleep 5
shot new-project-hi

# The brief, in the chat's box, with both files chosen in the file dialog "+" opens.
drive click 211 858
until dialog -Action find; do sleep 0.5; done
dialog -Action choose -Folder "$(wslpath -w "$work")" -Names '"sketch.png" "notes.md"'
sleep 6
shot composer
drive click 380 759 type "Launch Fernleaf" key shift+Return \
  type "A landing page for Fernleaf, a plant shop, with a waitlist." sleep 0.5
shot brief
# The project lead sets the project up as Fernleaf, and its team forms.
drive key Return sleep 6
shot named
shot team

# Opening agents, down to one that runs none. Leads are listed Marketing, Product, Tech. An opened
# agent is a drilldown: its head and name in the top row's corner, with the switch between its
# agents and its own output beside the listing's.
drive click 999 694 sleep 1
shot agent
drive click 1205 76 sleep 1.5
shot drilldown
drive click 1132 76 sleep 1 click 999 156 sleep 1 click 999 156 sleep 1.5
shot output
# The project lead in Migrations' trail, then the connections.
drive click 752 76 sleep 0.7 click 1349 76 sleep 1
shot connections

# The builder answers the project lead's question; Marketing gets its first task.
drive click 1287 76 sleep 0.5 click 380 815 type "Forest greens." key Return sleep 6
shot answered

# The other tabs, left to right. A tab's centre is where its label is on the 1400x900 window.
drive click 686 21 sleep 1
shot specs
drive click 740 21 sleep 1
shot tasks
# Raising a task: the form opens above the list.
drive click 1339 74 sleep 0.5 type "Add a pricing FAQ" click 700 175 type "Answer what people ask before they subscribe." sleep 0.5
shot tasks-raise
drive click 1339 74 sleep 0.5
drive click 792 21 sleep 1.5
shot files
# The cross asks before it removes.
drive click 757 119 sleep 0.7
shot files-confirm
drive click 848 21 sleep 1
shot budget
drive click 957 21 sleep 1
shot preview
drive click 1015 21 sleep 1
shot infra
# Settings: the project's name, intent and code directory first, then Ask me about, changed here,
# which reaches the daemon and the Log; then the Credentials part at the foot of the tab.
drive click 1073 21 sleep 1 click 1331 236 sleep 1
shot settings
drive scroll 1000 500 40 sleep 0.7 click 1000 876 sleep 0.7 scroll 1000 500 40 sleep 0.7
shot credentials
drive click 901 21 sleep 1.5
shot log

grep -m1 "Selected GPU adapter" "$work/app.log" || true
