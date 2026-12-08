#!/usr/bin/env bash
# A repository x100 did not create (R12) in the real window, on an X display the caller names and
# owns, such as a private Xvfb: x100d on the fake clock and x100-app, driven through that X server
# (xtest.py) and captured with xwd. A repository with history, a second branch and a remote opens
# as a project, whose project lead sets it up on review.toml's first turn so the tabs show; the Log says
# what it held and what x100 added. In Settings the builder tries to show
# ~/.cargo whole to the project's sandboxes, which is refused for the registry token it holds, then
# shows the toolchain's parts with the variables cargo needs and a build room. Builds nothing: run
# `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume the app's
# 1400x900 window at the screen's top left, with no window manager.
#
# Usage: capture-dogfood.sh DISPLAY [OUT_DIR]   (e.g. :97; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-dogfood.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=$root/target/debug
# Short, so the daemon's socket path stays well under the 108 characters a socket may have.
work=$(mktemp -d /tmp/x100-dogfood.XXXXXX)
daemon= app=

stop() {
  # Only the processes this script started.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
  rm -rf "$work"
}
trap stop EXIT

mkdir -p "$work/scripts"
cp "$here/review.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done
x100() { "$bin/x100" --socket "$work/data/x100d.sock" "$@"; }

repo=$work/x100
git init -q -b main "$repo"
g() { git -C "$repo" -c user.name=b -c user.email=b@x "$@"; }
printf '# Working here\n\nRun the four checks before you call a change done.\n' >"$repo/AGENTS.md"
printf '/target/\n' >"$repo/.gitignore"
g add -A && g commit -qm 'The rules'
printf '# x100\n' >"$repo/README.md"
g add -A && g commit -qm 'The readme'
request_spec "$repo"
g branch feature
g remote add origin "$work/origin.git"
fail() { echo "capture-dogfood: $*" >&2; exit 1; }
# The project lead sets the project up on the repository and waits for a reply, so the tabs show.
project=$(x100 new --dir "$repo" "Ship the Fernleaf site")
x100 log --project "$project" --all -f --until "Project lead began waiting for a reply" --timeout 120 >/dev/null ||
  fail "the project lead did not set the project up"

"$bin/x100-app" --socket "$work/data/x100d.sock" >"$work/app.log" 2>&1 &
app=$!
window() {
  for w in $(xwininfo -root -tree | grep '"x100' | awk '{print $1}'); do
    if [[ $(xprop -id "$w" _NET_WM_PID | awk '{print $3}') == "$app" ]]; then echo "$w"; fi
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
settled
shot() {
  xwd -id "$id" -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}
shot dogfood-start

# The Log, oldest at its foot: what the folder held and what x100 added.
drive click 901 21 sleep 1.5 scroll 1000 500 40 sleep 1
shot dogfood-log
x100 log --project "$project" --all | grep -q "Opened the repository on main" ||
  fail "the log does not say what the repository held"

# Settings, scrolled to the project's sandboxes: Shown read-only, Variables, Disk for each build,
# then Set. Erasing is End and BackSpace, as the input tool has no Ctrl.
erase=$(printf 'key BackSpace %.0s' $(seq 80))
shown_at=(1205 353) vars_at=(1205 417) room_at=(1288 481) set_at=(1359 539)
drive click 1073 21 sleep 1.5 scroll 1000 500 27 sleep 1
# ~/.cargo whole holds the registry's token: refused, and nothing is taken.
drive click "${shown_at[@]}" sleep 0.3 type "$HOME/.cargo" click "${set_at[@]}" sleep 2
shot dogfood-sandboxes-refused
x100 log --project "$project" --all | grep -q "Set what the project's sandboxes see" &&
  fail "a path holding credentials was taken"
# The toolchain's parts, the variables cargo needs and a build room: taken.
drive click "${shown_at[@]}" sleep 0.3 key End $erase type "$HOME/.cargo/bin:$HOME/.rustup" \
  click "${vars_at[@]}" sleep 0.3 type "CARGO_HOME=$HOME/.cargo RUSTUP_HOME=$HOME/.rustup" \
  click "${room_at[@]}" sleep 0.3 key End $erase type "70G" click "${set_at[@]}" sleep 2
x100 log --project "$project" --all -f --until "Set what the project's sandboxes see" --timeout 30 >/dev/null ||
  fail "the setting was not taken"
settled
shot dogfood-sandboxes-taken
