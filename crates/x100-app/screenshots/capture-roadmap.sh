#!/usr/bin/env bash
# The Tasks tab as a living roadmap, in the real window, on an X display the caller names and
# owns, such as a private Xvfb: x100d on the fake clock with roadmap.toml, beside this script, and
# x100-app, driven through that X server (xtest.py) and captured with xwd. The shop project leaves
# a task in each status the run holds and the builder stops Deploy; the todo project's worker
# records its page with the machine's Chrome or Chromium. The shots: the roadmap with finished
# work filtered out, then shown once the status filter is cleared, the epic collapsed, a task's
# thread after the builder's comment and its owner's answer, and the todo page's task thread with
# its recording's first frame, then a comment and the worker's answer. Each step waits on the
# daemon, read through the terminal interface's commands, and each shot on a settled screen.
# Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates
# assume the app's 1400x900 window at the screen's top left, with no window manager.
#
# Usage: capture-roadmap.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
[[ ${1:-} == :* ]] || { echo "usage: capture-roadmap.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
# Short, so the daemon's socket path stays well under the 108 characters a socket may have.
work=$(mktemp -d /tmp/x100-roadmap.XXXXXX)
daemon= app=

stop() {
  # Only the processes this script started.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts"
cp "$here/roadmap.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done
sock=$work/data/x100d.sock
x100() { "$bin/x100" --socket "$sock" "$@"; }
python3 -I "$here/run-uncontained.py" "$sock"
fail() { echo "capture-roadmap: $*" >&2; exit 1; }
# The id of the task titled $2 in project $1, once its status is $3, as `x100 tasks` names it.
task() {
  for _ in $(seq 240); do
    found=$(x100 tasks --project "$1" | awk -F'\t' -v t="$2" -v s="$3" '$4 == t && $2 == s { print $1 }')
    [[ -n $found ]] && { echo "$found"; return 0; }
    sleep 0.5
  done
  fail "no task \"$2\" in $3: $(x100 tasks --project "$1")"
}

# The shop first, so the window opens on it.
shop=$(x100 new --name "Fernleaf")
request_spec "$work/projects/fernleaf"
x100 send --project "$shop" "Launch the Fernleaf shop" >/dev/null
task "$shop" "Launch copy" done >/dev/null
task "$shop" "Add a newsletter link" open >/dev/null
deploy=$(task "$shop" Deploy in_progress)
x100 log --project "$shop" --all -f --until "Ops: Waiting on inbox" --timeout 120 >/dev/null
x100 stop task "$deploy" --project "$shop" >/dev/null
todo=$(x100 new --name "Todo")
request_spec "$work/projects/todo"
x100 send --project "$todo" "Record the todo page" >/dev/null
task "$todo" "Build the todo page" done >/dev/null
x100 log --project "$todo" --all -f --until "Wrote to the builder: The todo page is built" --timeout 120 >/dev/null

RUST_LOG=info "$bin/x100-app" --socket "$sock" >"$work/app.log" 2>&1 &
app=$!
app_shown
# The sidebar lists the projects in the order `x100 projects` prints them, a row every 41 pixels.
pick() {
  local row
  row=$(x100 projects | cut -f1 | grep -n "$1" | cut -d: -f1)
  click 50 $((66 + 41 * (row - 1)))
}
answered() { x100 log --project "$1" --all -f --until "$2" --timeout 120 >/dev/null; }

# The shop's Tasks tab: work in progress and planned, finished work filtered out by Status.
pick "$shop"
click 774 24
shot roadmap
# The status filter cleared: the finished work, in place.
click 1348 113
shot roadmap-finished
# The epic collapsed, with its roll-up and what under it waits for the builder.
click 620 150
shot roadmap-collapsed
click 620 150
# Landing page's thread in place of the tree, and a comment from its box, which reaches Site.
click 700 202
click 950 871
drive type "Make the hero bigger, please."
click 1342 876
answered "$shop" "a bigger hero is new work"
shot roadmap-thread

# The todo page's task, with the recording its worker made: its first frame shows at once.
pick "$todo"
click 774 24
click 1348 113
click 760 254
shot thread-first-frame
click 950 871
drive type "Can the button say Add todo?"
click 1342 876
answered "$todo" "the button will say Add todo"
shot thread-recording
echo "shop $shop todo $todo"
