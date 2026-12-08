#!/usr/bin/env bash
# The Tasks tab as a living roadmap, in the real window, on an X display the caller names and
# owns, such as a private Xvfb: x100d on the fake clock with roadmap.toml, beside this script, and
# x100-app, driven through that X server (xtest.py) and captured with xwd. The shop project leaves
# a task in each status the run holds and the builder stops Deploy; the todo project's worker
# records its page with the machine's Chrome or Chromium. The shots: the roadmap with finished
# work folded, then shown in place, a branch collapsed, a task's thread after the builder's comment
# and its owner's answer, the todo page's task thread with its recording's first frame, a comment
# and the worker's answer, and that recording's comments in Files. Each step waits on the daemon,
# read through the terminal interface's commands, or on the window holding still. Builds nothing:
# run `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume the app's
# 1400x900 window at the screen's top left, with no window manager.
#
# Usage: capture-roadmap.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-roadmap.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=$root/target/debug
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
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done
x100() { "$bin/x100" --socket "$work/data/x100d.sock" "$@"; }
fail() { echo "capture-roadmap: $*" >&2; exit 1; }
# The id of the task titled $2 in project $1, once its status is $3.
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
task "$shop" "Launch copy" Done >/dev/null
task "$shop" "Add a newsletter link" NewIdea >/dev/null
deploy=$(task "$shop" Deploy InProgress)
x100 log --project "$shop" --all -f --until "Ops began waiting" --timeout 120 >/dev/null
x100 stop task "$deploy" --project "$shop" >/dev/null
todo=$(x100 new --name "Todo")
request_spec "$work/projects/todo"
x100 send --project "$todo" "Record the todo page" >/dev/null
task "$todo" "Build the todo page" Done >/dev/null
x100 log --project "$todo" --all -f --until "Project lead began waiting for a reply" --timeout 120 >/dev/null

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
# Until two pictures a second apart are the same: a recording that plays never holds still, so a
# shot with one in view waits a set time instead.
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
# The sidebar lists the projects in the order `x100 projects` prints them, a row every 39 pixels.
pick() {
  local row
  row=$(x100 projects | cut -f1 | grep -n "$1" | cut -d: -f1)
  drive click 85 $((110 + 39 * (row - 1))) sleep 1
}

# The shop's Tasks tab: work in progress and planned, finished work folded away.
pick "$shop"
drive click 741 23
settled
shot roadmap
# The finished work, in place.
drive click 1356 68
settled
shot roadmap-finished
drive click 1356 68
# The epic collapsed, with its roll-up and what under it needs the builder.
drive click 618 143
settled
shot roadmap-collapsed
drive click 618 143
settled
# Landing page's thread beside the tree, and a comment from its box, which reaches Site.
drive click 900 203
settled
drive click 1175 871 type "Make the hero bigger, please." sleep 0.3 click 1344 876
x100 log --project "$shop" --all -f --until "a bigger hero is new work" --timeout 120 >/dev/null
settled
shot roadmap-thread

# The todo page's task, with the recording its worker made: its first frame shows at once.
pick "$todo"
drive click 741 23 sleep 1 click 1356 68 sleep 1 click 800 255 sleep 0.6
shot thread-first-frame
drive click 1175 871 type "Can the button say Add todo?" sleep 0.3 click 1344 876
x100 log --project "$todo" --all -f --until "the button will say Add todo" --timeout 120 >/dev/null
sleep 4
shot thread-recording
# The recording's comments, from its card in Files, and the worker's answer.
drive click 792 23 sleep 2 click 647 417 sleep 1
drive click 1185 871 type "Is this the final copy?" sleep 0.3 click 1344 876
x100 log --project "$todo" --all -f --until "Yes: the recording shows the page" --timeout 120 >/dev/null
sleep 4
shot files-comments
echo "shop $shop todo $todo"
