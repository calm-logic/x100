#!/usr/bin/env bash
# Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first.
# Coordinates assume the app's 1400x900 window at the screen's top left, with no window manager.
# Where llvmpipe's Vulkan draws nothing on Xvfb, set VK_ICD_FILENAMES=/nonexistent.json so the
# app draws with OpenGL instead.
#
# Usage: capture-agent-pages.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-agent-pages.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=${CARGO_TARGET_DIR:-$root/target}/debug
work=$(mktemp -d /tmp/x100-pages.XXXXXX)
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
  echo "capture-agent-pages: $what never happened" >&2
  exit 1
}

mkdir -p "$work/scripts"
cp "$root/crates/x100-orch/tests/scripts/fernleaf.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
within 120 "the daemon's socket" test -S "$sock"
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
project=$(x100 new --name "Fernleaf")
brief_spec "$work/projects/fernleaf"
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

# The builder sends the brief; the script runs to its end and the agents wait.
x100 send --project "$project" "Launch Fernleaf" >/dev/null
x100 log --project "$project" -f --until "The site is in; the PRD is next." --timeout 180 >/dev/null
shot agents-tab
click 720 127
shot agents-run
click 643 127
shot agents-folded
drive move 380 300 scroll 380 300 -60
settled
click 300 358
shot side-panel
