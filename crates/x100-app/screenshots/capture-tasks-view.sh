#!/usr/bin/env bash
# The Tasks view's filters, search and forms, in the real window, on an X display the caller names
# and owns, such as a private Xvfb: x100d on the fake clock with roadmap.toml, beside this script,
# and x100-app, driven through that X server (xtest.py) and captured with xwd. While the shop
# project runs, clock.py moves the fake clock on a few minutes at a time, so its tasks' times are
# spread out as a real run's are. The shots: the Status column's popover; two columns filtered,
# each with its pill; a search; the timeline; the timeline's list of fields; the chart over all of
# the project's life. Each step waits on the daemon, read through the terminal interface's
# commands, or on the window holding still. Builds nothing: run
# `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume the app's
# 1400x900 window at the screen's top left, with no window manager.
#
# Usage: capture-tasks-view.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-tasks-view.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=$root/target/debug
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
  --fake-harness "$bin/x100d-fake-harness" --fake-clock "$start" --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done
x100() { "$bin/x100" --socket "$work/data/x100d.sock" "$@"; }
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
python3 -I "$here/clock.py" "$work/data/x100d.sock" "$start" 60000 0.25 "$work/clock.stop" \
  >"$work/clock.log" 2>&1 &
clock=$!
shop=$(x100 new --name "Fernleaf")
request_spec "$work/projects/fernleaf"
x100 send --project "$shop" "Launch the Fernleaf shop" >/dev/null
x100 log --project "$shop" --all -f --until "Ops began waiting" --timeout 120 >/dev/null
touch "$work/clock.stop"
wait "$clock" || fail "the clock stopped early: $(cat "$work/clock.log")"
clock=
task "$shop" "Launch copy" done >/dev/null
task "$shop" "Add a newsletter link" new_idea >/dev/null
deploy=$(task "$shop" Deploy any)
x100 stop task "$deploy" --project "$shop" >/dev/null

RUST_LOG=info "$bin/x100-app" --socket "$work/data/x100d.sock" >"$work/app.log" 2>&1 &
app=$!

# The main window, once it shows: it is named after the project, which the opening one is not.
window() {
  for w in $(xwininfo -root -tree | grep '"x100 · Fernleaf"' | awk '{print $1}'); do
    if [[ $(xprop -id "$w" _NET_WM_PID | awk '{print $3}') == "$app" ]] &&
      xwininfo -id "$w" | grep -q IsViewable; then
      echo "$w"
      return
    fi
  done
}
until [[ -n $(window) ]]; do sleep 0.2; done
id=$(window)
drive() { python3 -I "$here/xtest.py" "$id" "$@"; }
picture() {
  xwd -id "$id" -silent -out "$work/still.xwd" 2>/dev/null &&
    ffmpeg -loglevel error -i "$work/still.xwd" -f rawvideo -pix_fmt rgb24 - | md5sum
}
# Until two pictures a second apart are the same.
settled() {
  for _ in $(seq 120); do
    a=$(picture) || a=
    sleep 1
    b=$(picture) || b=
    [[ -n $a && $a == "$b" ]] && return 0
  done
  fail "the window never held still"
}
shot() {
  xwd -id "$id" -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}
settled

# The Tasks tab, and the Status column's popover: the statuses not finished are on.
drive click 741 23
settled
drive click 1281 113
settled
shot tasks-view-column-popover
# Workers filtered to Ops and Forms as well: a pill on each column.
drive click 900 650 sleep 0.5 click 1136 113 sleep 1 click 1010 270 sleep 0.4 click 1017 238
drive sleep 0.5 click 900 650
settled
shot tasks-view-two-pills
# The Workers filter cleared from its pill, and a search for the newsletter.
drive click 1207 113 sleep 0.6 click 622 70 sleep 0.6 type "newsletter"
settled
shot tasks-view-search
# Escape clears it; the timeline, from the form factor.
drive key Escape sleep 0.6 click 1345 70 sleep 0.8 click 1280 146
settled
shot tasks-view-timeline
# The timeline's list of every field, from the filter icon.
drive click 656 70
settled
shot tasks-view-timeline-filters
# The chart, over all of the project's life.
drive click 900 700 sleep 0.5 click 1340 70 sleep 0.8 click 1270 181 sleep 1 click 1362 127
settled
shot tasks-view-chart
echo "shop $shop"
