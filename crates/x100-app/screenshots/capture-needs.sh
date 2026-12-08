#!/usr/bin/env bash
# What needs the builder, in the real window, on an X display the caller names and owns, such as
# a private Xvfb: x100d on the fake clock with needs.toml, beside this script, and x100-app,
# driven through that X server (xtest.py) and captured with xwd. Three projects leave a question,
# a budget reached, a task the daemon gave up, a stopped task and a paused project waiting; the
# shots are the list across projects, the stopped project's Tasks tab, and the whole screen just
# after a notification. Notifications go to a D-Bus session bus of this script's own on that
# display (lib.sh's private_bus), never the desktop's. Each step waits on the daemon, read through
# the terminal interface's commands. Builds nothing: run
# `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume the app's 1400x900 window at the screen's top left, with no window
# manager.
#
# Usage: capture-needs.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-needs.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=$root/target/debug
# Short, so the daemon's socket path stays well under the 108 characters a socket may have.
work=$(mktemp -d /tmp/x100-needs.XXXXXX)
daemon= app=

stop() {
  # Only the processes this script started, and what its own bus started for it.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  stop_private_bus
  wait 2>/dev/null || true
}
trap stop EXIT

# A session bus of its own on this display, so a notification shows there and nowhere else.
private_bus

mkdir -p "$work/scripts"
cp "$here/needs.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done
x100() { "$bin/x100" --socket "$work/data/x100d.sock" "$@"; }
fail() { echo "capture-needs: $*" >&2; exit 1; }
waiting() { x100 waiting | cut -f3 | sort | tr '\n' ' '; }
until_waiting() {
  for _ in $(seq 240); do
    [[ $(waiting) == *"$1"* ]] && return 0
    sleep 0.5
  done
  fail "nothing waits as $1: $(waiting)"
}

# Alpha first, so the window opens on it.
alpha=$(x100 new --name "Alpha")
request_spec "$work/projects/alpha"
x100 send --project "$alpha" "START ALPHA" >/dev/null
until_waiting "Question"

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
still=
for _ in $(seq 120); do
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

# Beta's lead gives its task up after three crashes; Gamma's worker is mid-command.
beta=$(x100 new --name "Beta")
request_spec "$work/projects/beta"
x100 send --project "$beta" "START BETA" >/dev/null
until_waiting "Stuck"
gamma=$(x100 new --name "Gamma")
request_spec "$work/projects/gamma"
x100 send --project "$gamma" "START GAMMA" >/dev/null
for _ in $(seq 240); do
  form=$(x100 tasks --project "$gamma" | awk -F'\t' '$4 == "Build the booking form" && $2 == "InProgress" { print $1 }')
  written=$(x100 tasks --project "$gamma" | awk -F'\t' '$4 == "Write the form" { print $1 }')
  [[ -n $form && -n $written ]] && break
  sleep 0.5
done
[[ -n $form && -n $written ]] || fail "Gamma's worker never had its task"
# Its turn writes the file, then runs a command that does not end.
sleep 3

# The builder stops the lead's task with its worker under it, then pauses Gamma.
x100 stop task "$form" --project "$gamma" >/dev/null
until_waiting "Stopped"
x100 pause --project "$gamma" >/dev/null
until_waiting "Paused"
sleep 1.5
# The whole screen, while the last notifications are up.
xwd -root -silent -out "$work/screen.xwd"
ffmpeg -loglevel error -y -i "$work/screen.xwd" "$out/needs-notified.png"
echo "captured $out/needs-notified.png"

# The list across projects, from the sidebar's first row, once the notifications have gone.
sleep 12
drive click 85 31 sleep 1.5
shot needs
# Gamma's Tasks tab: the stopped tasks, and the pause in the tab bar. The sidebar lists the
# projects in the order `x100 projects` prints them, a row every 39 pixels.
row=$(x100 projects | cut -f1 | grep -n "$gamma" | cut -d: -f1)
drive click 85 $((110 + 39 * (row - 1))) sleep 1.5
drive click 741 23 sleep 1.5
shot needs-stopped
echo "beta $beta gamma $gamma"
x100 waiting
echo "notifications the app logged as failed:"
grep -c "desktop notification could not be shown" "$work/app.log" || true
