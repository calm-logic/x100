#!/usr/bin/env bash
# Review before merge (R7) in the real window, on an X display the caller names and owns, such as
# a private Xvfb: x100d on the fake clock with review.toml, beside this script, and x100-app, driven
# through that X server (xtest.py) and grabbed with xwd. The project starts in a folder whose README
# the worker rewrites without one of its lines. The project lead asks the builder to say go; the
# builder turns review before landing on in Settings and sets a check command with a limit of a
# second, then says go. The shots: the check on the worker's merge into main stopped at its limit,
# as a card in the lead chat with what it printed and its Review, Check again and Send back buttons
# (review-timeout); the limit raised to thirty minutes (review-settings); Check again passed and the
# merge waiting in the dock (review-card); the merge's review from the dock's Review button, with
# its checks, report and diff (review-diff); a comment on the line the merge removes and the
# worker's answer (review-removed); a comment on a line and its answer (review-comment); the merge
# sent back with a note and come up again with the line changed (review-again); main moved under it
# by hand, so Approve lands nothing and the review waits again (review-moved); and the tasks Done
# once it lands (review-done). Each step waits on the daemon, read through the terminal interface's
# commands, and each shot on a settled screen. Builds nothing: run
# `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume the app's
# 1400x900 window at the screen's top left, with no window manager.
#
# Usage: capture-review.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
[[ ${1:-} == :* ]] || { echo "usage: capture-review.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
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
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
within 120 "the daemon's socket" test -S "$sock"
x100() { "$bin/x100" --socket "$sock" "$@"; }
python3 -I "$here/run-uncontained.py" "$sock"

listed() { x100 waiting | grep -qF "$1"; }
until_logged() { x100 log --project "$shop" --all -f --until "$1" --timeout 120 >/dev/null; }
logged_times() { (($(x100 log --project "$shop" --all | grep -cF "$2") >= $1)); }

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

# Settings: review before landing on, and a check given a second.
click 1041 24
click 1270 510
click 1213 612
until_logged "Set review before landing: on"
click 1240 551
drive type 'echo compiling 3 crates; echo running the slow suite; sleep 3; echo test result: ok. 3 passed' \
  key Return
within 240 "the check command" logged_times 1 "Set the check command"
click 1310 634
drive key End key BackSpace key BackSpace key BackSpace type 1s key Return
within 240 "the limit of a second" logged_times 2 "Set the check command"
# The builder says go; the worker's merge into main is checked and runs past its limit.
click 380 820
drive type 'Go ahead' key Return
within 480 "the check that could not run" listed 'Check could not run'
shot review-timeout
# The limit raised to thirty minutes.
click 1310 634
drive key End key BackSpace key BackSpace type 30m key Return
within 240 "the limit of thirty minutes" logged_times 3 "Set the check command"
shot review-settings
# Check again on the card: it passes, and the merge waits in the dock.
click 328 711
within 480 "the merge to review" listed 'Merge to review'
shot review-card
# Its review: the checks, the report, and the diff, with the README's removed line.
click 230 761
shot review-diff
# A comment on the removed line reaches Site, whose task removed it, which answers.
click 1100 292
drive type 'Why did this line go?' key Return
until_logged 'the README need not'
shot review-removed
# A comment on line 9, the heading, reaches Site, which wrote it and answers.
click 1100 786
drive type 'Name the farm in full: Fernleaf Farms.' key Return
until_logged "Agreed: I will name"
drive move 1170 600 scroll 1170 600 3
shot review-comment
# Sent back with a note, the work comes up again as a new merge with the line changed.
click 770 753
drive type 'Use the full name in the heading and the title.'
click 1306 80
within 480 "the merge made again" logged_times 2 "Held for the builder: merge"
shot review-again
# Main moves under it: the builder commits the stylesheet by hand, so the merge made again no longer
# brings it. Approve lands nothing, and the review waits again.
printf '%s\n' 'body {' '  font-family: Georgia, serif;' '  margin: 4rem auto;' '  max-width: 36rem;' '}' \
  'h1 { color: #2f6b3a; }' >"$work/fernleaf/style.css"
git -C "$work/fernleaf" add style.css
git -C "$work/fernleaf" -c user.name=builder -c user.email=builder@localhost commit -qm 'The stylesheet, by hand'
click 1214 80
within 480 "the review asked again" listed 'review again'
shot review-moved
# Approved again, it lands, and the tasks are Done once the lead has reflected on its task.
click 1214 89
until_logged 'Merged the work'
until_logged 'Ended the reflection'
click 680 115
click 1347 113
shot review-done
echo "project $shop"
