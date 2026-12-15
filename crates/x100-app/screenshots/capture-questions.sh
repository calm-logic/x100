#!/usr/bin/env bash
# The question dock in the real window, on an X display the caller names and owns, such as a private
# Xvfb: x100d on the fake clock with x100-orch's scripts-single/questions.toml, and x100-app, driven
# through that X server (xtest.py) and grabbed with xwd. The project lead asks three questions and
# waits. The shots: the dock with the first of three (questions-three), the dock folded
# (questions-folded), unfolded and answered by typing an option's number in the box
# (questions-number), the next answered by a click on an option (questions-click), and the last
# answered in the builder's own words (questions-freeform). Each step waits on the daemon, read
# through the terminal interface's commands, and each shot on a settled screen.
# Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume
# the app's 1400x900 window at the screen's top left, with no window manager.
#
# Usage: capture-questions.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
[[ ${1:-} == :* ]] || { echo "usage: capture-questions.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
work=$(mktemp -d /tmp/x100-questions.XXXXXX)
daemon= app=

stop() {
  # Only the processes this script started.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts"
sed 's/Received {{input}} No reply needed/Thanks, I’ve recorded your answer./' \
  "$here/../../x100-orch/tests/scripts-single/questions.toml" > "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
within 120 "the daemon's socket" test -S "$sock"
x100() { "$bin/x100" --socket "$sock" "$@"; }
# Where no sandbox can be made, no connection would start without this.
python3 -I "$here/run-uncontained.py" "$sock"

questions() { [[ $(x100 waiting | awk -F'\t' -v p="$project" '$1 == p && $3 == "Question"' | wc -l) == "$1" ]]; }
answered() { x100 chat --project "$project" | grep -qF -- "$1"; }

clock_runs "$sock" 1794387600000 1000 0.1
project=$(x100 new --name "Asks")
request_spec "$work/projects/asks"
x100 send --project "$project" "Ask me three things" >/dev/null
within 240 "three questions" questions 3

RUST_LOG=info "$bin/x100-app" --socket "$sock" >>"$work/app.log" 2>&1 &
app=$!
app_shown

click 50 66
shot questions-three
click 202 563
shot questions-folded
click 202 563
drive click 380 820 key 2
within 120 "the answer by number" questions 2
shot questions-number
click 260 638
within 120 "the answer by a click" questions 1
shot questions-click
drive click 380 820 type 'Tomorrow at noon' key Return
within 120 "the answer in words" answered 'Tomorrow at noon'
within 120 "the last question settled" questions 0
shot questions-freeform
clock_stops
