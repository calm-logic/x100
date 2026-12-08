#!/usr/bin/env bash
# Review before merge (R7) in the real window, on an X display the caller names and owns, such as
# a private Xvfb: x100d on the fake clock with review.toml, beside this script, and x100-app, driven
# through that X server (xtest.py) and captured with xwd. The project starts in a folder whose README
# the worker rewrites without one of its lines. The project lead asks the builder to say go; the builder
# chooses in Settings that merges into main wait and sets a check command, choosing every merge over
# the default of into main only, with a limit of a second, then says go. The shots: the worker's merge into its lead's branch stopped by
# the check running past its limit, with what it printed, in the list of what needs the builder; the
# setting with the limit raised; the chat's card saying the report waits for review once Check again
# has let the work up; the merge's review with its diff; a comment on the line the merge removes and
# the worker's answer; a comment on a line and its answer; the merge sent back and come up again,
# with the chat's cards; main moved under it by hand, so Approve lands nothing and the card says it
# waits for review again; and Done once it lands. Each step waits on the daemon, read through the
# terminal interface's commands, or on the window holding still. Builds nothing: run
# `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume the app's
# 1400x900 window at the screen's top left, with no window manager.
#
# Usage: capture-review.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-review.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=$root/target/debug
# Short, so the daemon's socket path stays well under the 108 characters a socket may have.
work=$(mktemp -d /tmp/x100-review.XXXXXX)
daemon= app=

stop() {
  # Only the processes this script started.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts"
cp "$here/review.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done
x100() { "$bin/x100" --socket "$work/data/x100d.sock" "$@"; }
fail() { echo "capture-review: $*" >&2; exit 1; }
# Until `x100 waiting` lists a line with $1.
listed() {
  for _ in $(seq 240); do
    x100 waiting | grep -q "$1" && return 0
    sleep 0.5
  done
  fail "nothing listed with \"$1\": $(x100 waiting)"
}

mkdir -p "$work/fernleaf"
printf '%s\n' '# Fernleaf' '' "The farm's site." 'A farm in the valley, by the river.' 'Open on Saturdays.' \
  >"$work/fernleaf/README.md"
shop=$(x100 new --dir "$work/fernleaf")
request_spec "$work/fernleaf"
x100 send --project "$shop" "Ship the Fernleaf site" >/dev/null
x100 log --project "$shop" --all -f --until "Project lead began waiting for a reply" --timeout 120 >/dev/null

RUST_LOG=info "$bin/x100-app" --socket "$work/data/x100d.sock" >"$work/app.log" 2>&1 &
app=$!

window() {
  for w in $(xwininfo -root -tree | grep '"x100' | awk '{print $1}'); do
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

# Settings: merges into main wait for the builder, and a check given a second, which runs before
# the merge into main only until the builder chooses every merge beside it.
drive click 1073 22 sleep 1
settled
drive click 1256 392 sleep 1 click 1200 528 sleep 0.3 \
  type 'echo compiling 3 crates; echo running the slow suite; sleep 3; echo test result: ok. 3 passed' \
  sleep 0.3 click 1290 656 key End key BackSpace key BackSpace key BackSpace type 1s sleep 0.3 \
  click 1238 721 sleep 0.3 click 1359 842 sleep 1
settled
# The builder says go; the worker's merge into Tech's branch is checked and runs past its limit.
drive click 380 820 sleep 0.3 type 'Go ahead' key Return
listed 'Check could not run'
drive click 85 31 sleep 1
settled
shot review-timeout
# The limit raised to thirty minutes, with the team's rows above it now.
drive click 85 110 sleep 1 click 1073 22 sleep 1
settled
drive scroll 1000 600 5 sleep 1
settled
drive click 1290 409 key End key BackSpace key BackSpace type 30m sleep 0.3 click 1349 598 sleep 1
settled
shot review-settings
# Check again: it passes, the work comes up, and the project lead's report waits for review.
drive click 85 31 sleep 1 click 323 190
listed 'Merge to review'
drive click 85 110 sleep 1
settled
shot review-card
drive click 85 31 sleep 1
settled
shot review-needs
# Its review: the check that passed, the report, and the diff, with the README's removed line.
drive click 236 137 sleep 2
settled
shot review-diff
# A comment on the removed line reaches Site, whose task removed it, which answers.
drive click 1100 278 sleep 0.5 type 'Why did this line go?' key Return
x100 log --project "$shop" --all -f --until 'the README need not' --timeout 120 >/dev/null
sleep 1
settled
shot review-removed
# A comment on line 9, the heading, reaches Site, which wrote it and answers.
drive click 1100 716 sleep 0.5 type 'Name the farm in full: Fernleaf Farms.' key Return
x100 log --project "$shop" --all -f --until "Agreed: I will name" --timeout 120 >/dev/null
sleep 1
settled
shot review-comment
# Sent back with a note, the work comes up the tree again as a new merge with the line changed.
drive click 767 509 sleep 0.3 type 'Use the full name in the heading and the title.' sleep 0.3 click 1307 79
sleep 3
listed 'Merge to review'
sleep 2
settled
shot review-again
# Main moves under it: the builder commits the stylesheet by hand, so the merge made again no longer
# brings it. Approve lands nothing, and the chat's card says it waits for review again.
printf '%s\n' 'body {' '  font-family: Georgia, serif;' '  margin: 4rem auto;' '  max-width: 36rem;' '}' \
  'h1 { color: #2f6b3a; }' >"$work/fernleaf/style.css"
git -C "$work/fernleaf" add style.css
git -C "$work/fernleaf" -c user.name=builder -c user.email=builder@localhost commit -qm 'The stylesheet, by hand'
drive click 1220 79
listed 'review again'
drive click 85 110 sleep 1
settled
shot review-moved
# Approved again from its review, it lands, and the chat's card says Done.
drive click 85 31 sleep 1 click 236 137 sleep 2
settled
drive click 1220 79
x100 log --project "$shop" --all -f --until 'Merged' --timeout 120 >/dev/null
sleep 2
settled
shot review-done
echo "project $shop"
