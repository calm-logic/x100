#!/usr/bin/env bash
# Settings for every project in the real window, on an X display the caller names and owns, such as a
# private Xvfb: x100d on the fake clock with the Fernleaf script and no project, x100-app, driven
# through that X server (xtest.py) and grabbed with xwd. The gear at the foot of the sidebar opens the
# settings over the window; a stall timeout it cannot read is refused beside its field; 600s is taken
# and shown as the daemon holds it, 10m; and in the Sandbox section running without a sandbox asks
# before it turns on (daemon-settings-end is that section before the ask). It only takes the
# pictures: the daemon's side of each step is checked by `tests/daemon_settings.rs`. Each step waits
# for the page to change after Return or a click, and each shot on a settled screen.
# Builds nothing: run `cargo build -p x100d -p x100-app --bins` first. Coordinates assume the app's
# 1400x900 window at the screen's top left, with no window manager.
#
# Usage: capture-daemon-settings.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-daemon-settings.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
work=$(mktemp -d /tmp/x100-ds.XXXXXX)
daemon= app=

stop() {
  # Only the processes this script started.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$root/crates/x100-orch/tests/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
within 120 "the daemon's socket" test -S "$work/data/x100d.sock"

RUST_LOG=info "$bin/x100-app" --socket "$work/data/x100d.sock" >"$work/app.log" 2>&1 &
app=$!
app_shown

moved() {
  grab now
  (($(cmp -l "$work/was.xwd" "$work/now.xwd" | wc -l) >= caret))
}
answered() {
  settled
  grab was
  drive "$@"
  within 120 "the page's answer" moved
}
erase="key End key BackSpace key BackSpace key BackSpace key BackSpace key BackSpace key BackSpace"

# No project yet: Escape closes the source list, and the gear at the sidebar's foot opens the page.
drive key Escape
click 26 871
shot daemon-settings
# The stall timeout's field: a value the app cannot read is refused beside it, and nothing is sent.
stall=(1086 380)
click "${stall[@]}"
drive $erase type soon
answered key Return
shot daemon-settings-refused
# 600s is taken, and the field and the row say it as the daemon holds it, 10m, with Default beside.
click "${stall[@]}"
drive $erase type 600s
answered key Return
shot daemon-settings-set
# The Sandbox section, where running without a sandbox asks before it turns on.
click 278 350
shot daemon-settings-end
answered click 1126 251
shot daemon-settings-unsafe
