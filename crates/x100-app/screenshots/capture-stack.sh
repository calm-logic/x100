#!/usr/bin/env bash
# The approval stack in the real window and the terminal, on a private X display and a private tmux
# server. x100d runs on the fake clock with stack.toml, beside this script. The project lead posts two
# questions; the script then stops the daemon, appends the events of a held command to the project's
# log (the fake harness does not send commands through the gate), and starts the daemon again. The
# shots: the dock on the approval and on a question, folded, a command at the dock's height cap, the
# agent's thread with its Open in chat link, and the terminal's dock on an approval and on a question.
# Builds nothing: run `cargo build -p x100d -p x100-app --bins --example seed_stack` first. Coordinates
# assume the app's 1400x900 window at the screen's top left, with no window manager.
#
# Usage: capture-stack.sh DISPLAY [OUT_DIR]   (e.g. :97; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-stack.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=${X100_BIN:-$root/target/debug}
work=$(mktemp -d /tmp/x100-stack.XXXXXX)
daemon= app=
session=stack$$

stop() {
  tmux -L "$session" kill-server 2>/dev/null || true
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts" "$out"
cp "$here/stack.toml" "$work/scripts/fake.toml"
fail() { echo "capture-stack: $*" >&2; exit 1; }
start_daemon() {
  "$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
    --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >>"$work/daemon.log" 2>&1 &
  daemon=$!
  until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done
}
stop_daemon() {
  kill "$daemon"
  wait "$daemon" 2>/dev/null || true
  daemon=
  rm -f "$work/data/x100d.sock"
}
x100() { "$bin/x100" --socket "$work/data/x100d.sock" "$@"; }
seed() { "$bin/examples/seed_stack" seed "$work/ids.json" "$work/data" "$project" 1794387600000 "$1" "$2"; }

start_daemon
project=$(x100 new --name Fernleaf "Launch Fernleaf")
x100 log --project "$project" --all -f --until "Lead went idle" --timeout 120 >/dev/null
"$bin/examples/seed_stack" ids "$work/data/x100d.sock" "$project" "$work/ids.json"
stop_daemon
seed 0 1
start_daemon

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
sleep 6
until [[ -n $(window) ]]; do sleep 0.2; done
id=$(window)
drive() { python3 -I "$here/xtest.py" "$id" "$@"; }
shot() {
  xwd -id "$id" -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}
drive click 70 65 sleep 3
shot stack-approval
drive click 430 820 key alt+Down sleep 1
shot stack-question
drive click 543 122 sleep 1
shot stack-open-in-chat
drive click 200 609 sleep 1
shot stack-folded

tui_shot() {
  local page=$out/.$1.html
  tmux -L "$session" capture-pane -p -e -t tui >"$work/$1.ansi"
  python3 -I "$here/ansi-html.py" "$work/$1.ansi" "$page"
  systemd-run --user --scope -q chromium --headless --disable-gpu --hide-scrollbars \
    --window-size=1140,760 --screenshot="$out/$1.png" "file://$page" >/dev/null 2>&1
  rm -f "$page"
  echo "captured $out/$1.png"
}
tmux -L "$session" new-session -d -x 120 -y 38 -s tui \
  "TERM=xterm-256color $bin/x100 --socket $work/data/x100d.sock"
sleep 3
tmux -L "$session" send-keys -t tui Enter
sleep 3
tui_shot stack-tui-approval
tmux -L "$session" send-keys -t tui M-Down
sleep 1
tui_shot stack-tui-question

tmux -L "$session" kill-server
kill "$app"
wait "$app" 2>/dev/null || true
app=
stop_daemon
seed 63 2
seed merge 3
start_daemon
RUST_LOG=info "$bin/x100-app" --socket "$work/data/x100d.sock" >"$work/app2.log" 2>&1 &
app=$!
sleep 6
until [[ -n $(window) ]]; do sleep 0.2; done
id=$(window)
drive click 70 65 sleep 3
drive click 430 820 key alt+Down sleep 1
shot stack-cap
drive key alt+Down sleep 1
shot stack-merge
