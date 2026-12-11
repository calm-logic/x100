#!/usr/bin/env bash
# The small icon buttons and their tooltips, and a paging control that shows only when there is
# more, in the real window, on an X display the caller names and owns, such as a private Xvfb:
# x100d on the fake clock playing review.toml with two files of 1,900 lines added, so the merge's
# diff is two pages, and x100-app, captured with xwd. The shots: the Log's two toggles with
# Show housekeeping's tooltip (icons-log), the review's first page with Next page's tooltip and no
# previous (icons-review-next), and its second page with Previous page and no next
# (icons-review-previous). Each step waits on the daemon, read through the terminal interface's
# commands, and each shot on a settled screen.
# Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first.
# Coordinates assume the app's 1400x900 window at the screen's top left, with no window manager.
# Where llvmpipe's Vulkan draws nothing on Xvfb (an agent's sandbox), set
# VK_ICD_FILENAMES=/nonexistent.json so the app draws with OpenGL instead.
#
# Usage: capture-icons.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
[[ ${1:-} == :* ]] || { echo "usage: capture-icons.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
work=$(mktemp -d /tmp/x100-icons.XXXXXX)
daemon= app=

stop() {
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts"
sed 's|  { run = "printf|  { run = "seq 1 1900 > zy-numbers.txt; seq 1 1900 > zz-numbers.txt" },\n  { run = "printf|' \
  "$here/review.toml" >"$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
within 120 "the daemon's socket" test -S "$sock"
x100() { "$bin/x100" --socket "$sock" "$@"; }
python3 -I "$here/run-uncontained.py" "$sock"

listed() { x100 waiting | grep -qF "$1"; }
until_logged() { x100 log --project "$shop" --all -f --until "$1" --timeout 120 >/dev/null; }

mkdir -p "$work/fernleaf"
printf '%s\n' '# Fernleaf' '' "The farm's site." 'A farm in the valley, by the river.' 'Open on Saturdays.' \
  >"$work/fernleaf/README.md"
shop=$(x100 new --dir "$work/fernleaf")
request_spec "$work/fernleaf"
x100 send --project "$shop" "Ship the Fernleaf site" >/dev/null
until_logged "Lead: Waiting on inbox"

RUST_LOG=info "$bin/x100-app" --socket "$sock" >"$work/app.log" 2>&1 &
app=$!
app_shown

click 1041 24
click 1270 510
click 1213 612
until_logged "Set review before landing: on"
click 380 820
drive type 'Go ahead' key Return
within 480 "the merge to review" listed 'Merge to review'
click 903 24
drive move 623 66 sleep 0.6
shot icons-log
click 230 761
settled
drive move 1360 140 sleep 0.3 move 1375 133 sleep 0.6
shot icons-review-next
click 1375 133
drive move 1200 300
settled
drive move 1360 140 sleep 0.3 move 1375 133 sleep 0.6
shot icons-review-previous
