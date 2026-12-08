#!/usr/bin/env bash
# The objective in the real window: x100d on the fake clock with climb.toml, beside this script,
# and x100-app on the X11 display, driven through the X server (xtest.py) and captured with xwd.
# The builder starts a project, the project lead sets it up, the builder sets the objective in Settings
# with the eval's network on, and three rounds are scored, each ten higher; then the Budget tab's
# curve and rounds, and Settings' Objective part. Each step waits on the daemon, read through the
# terminal interface's commands, rather than on a guess at how long it takes. Builds nothing: run
# `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume the app's
# 1400x900 window.
#
# Usage: capture-climb.sh [OUT_DIR]   (default: this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
out=${1:-$here}
bin=$root/target/debug
# Short, so the daemon's socket path stays well under the 108 characters a socket may have.
work=$(mktemp -d /tmp/x100-climb.XXXXXX)
daemon= app=

stop() {
  # Only the processes this script started.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts"
cp "$here/climb.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done

RUST_LOG=info "$bin/x100-app" --socket "$work/data/x100d.sock" >"$work/app.log" 2>&1 &
app=$!

# This run's window, by its process: the builder may have an x100 window of their own open. Only
# the one shown, as the process can own another that is not mapped, which xwd cannot read.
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
x100() { "$bin/x100" --socket "$work/data/x100d.sock" "$@"; }
fail() { echo "capture-climb: $*" >&2; exit 1; }

# The window is ready for typing once its picture holds still: drawn, and its opening played.
# Keys sent before that went astray under load.
still=
# The pixels only: xwd leaves the pad byte of each colour map entry unset, so its raw dump differs
# between two pictures of the same window.
picture() {
  xwd -id "$id" -silent -out "$work/still.xwd" 2>/dev/null &&
    ffmpeg -loglevel error -i "$work/still.xwd" -f rawvideo -pix_fmt rgb24 - | md5sum
}
for _ in $(seq 120); do
  # Until the window is mapped, xwd cannot read it.
  a=$(picture) || a=
  sleep 1
  b=$(picture) || b=
  [[ -n $a && $a == "$b" ]] && still=1 && break
done
[[ -n $still ]] || fail "the window never held still"
shot() {
  xwd -id "$id" -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}

# The first message; the project lead sets the project up as Climb. The message must arrive as typed.
create_from_picker "Climb"
request_spec "$work/projects/climb"
drive click 785 470 sleep 0.5 type "Climb" key shift+Return type "Raise the number in score.txt." key Return
for _ in $(seq 120); do
  project=$(x100 projects | cut -f1)
  [[ -n $project ]] && break
  sleep 0.5
done
[[ -n $project ]] || fail "no project was made"
x100 chat --project "$project" -f --until "Give me an objective" --timeout 120 >/dev/null ||
  fail "the project lead did not set the project up"
sent=$(x100 chat --project "$project" | awk -F'\t' '$2 == "you" { print $3; exit }')
[[ $sent == 'Climb\nRaise the number in score.txt.' ]] || fail "the first message arrived as: $sent"
sleep 1

# Settings: the Objective part, under the project's budget. The command, the round's budget and
# the network; the eval's time limit and the direction keep what they start with.
command="echo summary: three tests ran; cat score.txt"
drive click 1073 21 sleep 1.5
shot climb-settings-empty
drive click 1200 416 sleep 0.3 type "$command" click 1290 608 sleep 0.3 type "5" \
  click 1360 797 sleep 0.3 click 1359 854
x100 log --project "$project" -f --until "$command" --timeout 60 >/dev/null ||
  fail "the objective was not set as typed"

# Three rounds, each scored when the project lead reports it; the fourth it stops in.
x100 log --project "$project" -f --until "Opened round 4" --timeout 300 >/dev/null ||
  fail "three rounds were not scored"
sleep 2
drive click 848 21 sleep 1.5
shot climb-budget
# Settings' Objective part with the objective in force, below the Tech lead's rows.
drive click 1073 21 sleep 1.5 scroll 1000 500 3 sleep 1
shot climb-settings
