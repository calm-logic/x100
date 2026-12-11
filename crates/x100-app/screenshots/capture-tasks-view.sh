#!/usr/bin/env bash
# The Tasks view's filters, search and forms, in the real window, on an X display the caller names
# and owns, such as a private Xvfb: x100d on the fake clock with roadmap.toml, beside this script,
# and x100-app, driven through that X server (xtest.py) and captured with xwd. While the shop
# project runs, clock.py moves the fake clock on a few minutes at a time, so its tasks' times are
# spread out as a real run's are. The shots: the Status column's popover; two columns filtered,
# each with its pill; a search; the timeline; the timeline's list of fields; the chart over all of
# the project's life. Each step waits on the daemon, read through the terminal interface's
# commands, and each shot on a settled screen. Builds nothing: run
# `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume the app's
# 1400x900 window at the screen's top left, with no window manager.
#
# Usage: capture-tasks-view.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
[[ ${1:-} == :* ]] || { echo "usage: capture-tasks-view.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
# Short, so the daemon's socket path stays well under the 108 characters a socket may have.
work=$(mktemp -d /tmp/x100-tasks.XXXXXX)
start=1794387600000
daemon= app= clock=

stop() {
  # Only the processes this script started.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $clock ]] && kill "$clock" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts"
cp "$here/roadmap.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock "$start" >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done
sock=$work/data/x100d.sock
x100() { "$bin/x100" --socket "$sock" "$@"; }
python3 -I "$here/run-uncontained.py" "$sock"
fail() { echo "capture-tasks-view: $*" >&2; exit 1; }
# The id of the task titled $2 in project $1, once its status is $3 (as `x100 tasks` names it, such
# as done), or in any status for "any".
task() {
  for _ in $(seq 240); do
    found=$(x100 tasks --project "$1" |
      awk -F'\t' -v t="$2" -v s="$3" '$4 == t && (s == "any" || $2 == s) { print $1 }')
    [[ -n $found ]] && { echo "$found"; return 0; }
    sleep 0.5
  done
  fail "no task \"$2\" in $3: $(x100 tasks --project "$1")"
}

# A minute of the fake clock every quarter second while the shop runs, stopped once Ops waits on
# its job a day away, long before that job is due.
python3 -I "$here/clock.py" "$sock" "$start" 60000 0.25 "$work/clock.stop" \
  >"$work/clock.log" 2>&1 &
clock=$!
shop=$(x100 new --name "Fernleaf")
request_spec "$work/projects/fernleaf"
x100 send --project "$shop" "Launch the Fernleaf shop" >/dev/null
x100 log --project "$shop" --all -f --until "Ops: Waiting on inbox" --timeout 120 >/dev/null
touch "$work/clock.stop"
wait "$clock" || fail "the clock stopped early: $(cat "$work/clock.log")"
clock=
task "$shop" "Launch copy" done >/dev/null
task "$shop" "Add a newsletter link" open >/dev/null
deploy=$(task "$shop" Deploy any)
x100 stop task "$deploy" --project "$shop" >/dev/null

RUST_LOG=info "$bin/x100-app" --socket "$sock" >"$work/app.log" 2>&1 &
app=$!
app_shown

# The Tasks tab, and the Status column's popover: the statuses not finished are on.
click 774 24
click 1283 113
shot tasks-view-column-popover
# Agents filtered to Ops and Forms as well: a pill on each column.
click 900 650
click 1132 113
click 1012 270
click 1019 206
click 900 700
shot tasks-view-two-pills
# The Agents filter cleared from its pill, and a search for the newsletter.
click 1197 113
click 625 70
drive type "newsletter"
shot tasks-view-search
# Escape clears it; the timeline, from the form menu.
drive key Escape
click 1345 70
click 1282 146
shot tasks-view-timeline
# The timeline's list of every field, from the filter icon.
click 658 70
shot tasks-view-timeline-filters
# The chart, over all of the project's life.
drive key Escape
click 1340 70
click 1273 181
click 1364 127
shot tasks-view-chart
echo "shop $shop"
