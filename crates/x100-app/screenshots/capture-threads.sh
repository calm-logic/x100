#!/usr/bin/env bash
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
settled
click 1354 16
shot threads-thread
click 926 656
click 724 656
click 925 656
shot threads-thinking
click 568 774
click 366 729
shot threads-menu
click 444 727
shot threads-subagent
click 1056 17
click 715 744
click 689 743
shot threads-work
