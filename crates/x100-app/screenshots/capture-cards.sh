#!/usr/bin/env bash
# Needs as cards in the lead chat, in the real window, on an X display the caller names and owns, such as a
# private Xvfb: x100d on the fake clock with cards.toml, beside this script, and x100-app, driven through
# that X server (xtest.py) and grabbed with xwd. Orchard's lead chat holds a pause the builder resumed (a
# settled card), a stopped task and a pause (two open cards); Meadow's question waits in the dock and Grove
# is paused. The shots are Orchard's lead chat (cards.png) and, after a click on Meadow's number in the
# sidebar, every project's count with Meadow's chat showing its question in the dock (sidebar-count.png).
# Each step waits on the daemon, read through the terminal interface's commands, and each shot on a
# settled screen.
# Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume the
# app's 1400x900 window at the screen's top left, with no window manager.
#
# Usage: capture-cards.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-cards.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=${CARGO_TARGET_DIR:-$root/target}/debug
work=$(mktemp -d /tmp/x100-cards.XXXXXX)
daemon= app=

stop() {
  # Only the processes this script started.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

within() {
  local limit=$1 what=$2
  shift 2
  for _ in $(seq "$limit"); do
    "$@" && return
    sleep 0.25
  done
  echo "capture-cards: $what never happened" >&2
  exit 1
}

mkdir -p "$work/scripts"
cp "$here/cards.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
within 120 "the daemon's socket" test -S "$sock"
x100() { "$bin/x100" --socket "$sock" "$@"; }
# Where no sandbox can be made, no connection would start without this.
python3 -I "$here/run-uncontained.py" "$sock"

waits() { [[ $(x100 waiting | awk -F'\t' -v p="$1" '$1 == p { print $3 }' | sort | tr '\n' ' ') == "$2" ]]; }
page_runs() { [[ $(x100 tasks --project "$orchard" | awk -F'\t' '$4 == "Build the shop page" { print $2 }') == in_progress ]]; }
answered() { x100 chat --project "$1" | grep -q "$2"; }

orchard=$(x100 new --name "Orchard")
request_spec "$work/projects/orchard"
x100 send --project "$orchard" "START ORCHARD" >/dev/null
within 480 "Site's task under way" page_runs
x100 pause --project "$orchard" >/dev/null
within 120 "Orchard's pause" waits "$orchard" "Paused "
x100 resume --project "$orchard" >/dev/null
within 120 "Orchard's resume" waits "$orchard" ""
page=$(x100 tasks --project "$orchard" | awk -F'\t' '$4 == "Build the shop page" { print $1 }')
x100 stop task "$page" --project "$orchard" >/dev/null
within 120 "the stopped task" waits "$orchard" "Stopped "
x100 pause --project "$orchard" >/dev/null
within 120 "Orchard's second pause" waits "$orchard" "Paused Stopped "

meadow=$(x100 new --name "Meadow")
x100 send --project "$meadow" "ASK" >/dev/null
within 240 "Meadow's question" waits "$meadow" "Question "
grove=$(x100 new --name "Grove")
x100 send --project "$grove" "Hello." >/dev/null
within 240 "Grove's answer" answered "$grove" "Noted."
x100 pause --project "$grove" >/dev/null
within 120 "Grove's pause" waits "$grove" "Paused "

window() {
  for w in $(xwininfo -root -tree | grep '"x100' | awk '{print $1}'); do
    if [[ $(xprop -id "$w" _NET_WM_PID | awk '{print $3}') == "$app" ]] &&
      xwininfo -id "$w" | grep -q IsViewable; then
      echo "$w"
      return
    fi
  done
}
shown() { [[ -n $(window) ]]; }
grab() { xwd -root -silent -out "$work/$1.xwd"; }
caret=400
same() {
  grab settle
  local changed=$caret
  [[ -f $work/before.xwd ]] && changed=$(cmp -l "$work/before.xwd" "$work/settle.xwd" | wc -l)
  mv "$work/settle.xwd" "$work/before.xwd"
  ((changed < caret))
}
settled() {
  rm -f "$work/before.xwd"
  within 480 "a settled screen" same
}
RUST_LOG=info "$bin/x100-app" --socket "$sock" >>"$work/app.log" 2>&1 &
app=$!
within 240 "the app's window" shown
settled
id=$(window)
drive() { python3 -I "$here/xtest.py" "$id" "$@"; }
shot() {
  settled
  grab "$1"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}
click() {
  drive move "$1" "$2"
  settled
  drive click "$1" "$2"
}

# The sidebar lists the projects in the order `x100 projects` prints them, a row every 41 pixels. A
# project's number sits at the row's right, before its count of agents.
row() { x100 projects | cut -f1 | grep -n "$1" | cut -d: -f1; }
click 50 $((66 + 41 * ($(row "$orchard") - 1)))
shot cards
click 115 $((66 + 41 * ($(row "$meadow") - 1)))
shot sidebar-count
x100 waiting
