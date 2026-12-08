#!/usr/bin/env bash
# R16 in the real window: x100d on the fake clock with access.toml, x100-app on a private X
# display, driven through the X server (xtest.py) and captured with xwd. The daemon and the app run
# with a stand-in home holding photos/ and projects/foo, so the picker opens there and nothing of
# the builder's own home is shown. The builder types a message, opens the @ picker, opens photos/
# and chooses it, and names projects/foo plainly; the project lead sees the photos at once and asks for
# the folder, which waits for the builder in the list; approved, Settings lists both grants. It
# only takes the pictures: the daemon's side of each step is checked by `x100d/tests/access.rs`
# and the app's by `tests/access.rs`. Builds nothing: run `cargo build -p x100d -p x100-app --bins`
# first. Coordinates assume the app's 1400x900 window.
#
# Usage: capture-access.sh [OUT_DIR] [DISPLAY]
#   OUT_DIR   where the PNGs go (default: this directory)
#   DISPLAY   an X display to use; with none given a private Xvfb is started on a free number
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
out=${1:-$here}
bin=$root/target/debug
# Short, since the daemon's socket path must fit in a Unix socket's 108 bytes.
work=$(mktemp -d /tmp/x100-ac.XXXX)
daemon= app= xvfb=

stop() {
  # Only the processes this script started.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  [[ -n $xvfb ]] && kill "$xvfb" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

if [[ -n ${2:-} ]]; then
  export DISPLAY=$2
else
  n=91
  while [[ -e /tmp/.X11-unix/X$n || -e /tmp/.X$n-lock ]]; do n=$((n + 1)); done
  Xvfb ":$n" -screen 0 1600x1000x24 -nolisten tcp >"$work/xvfb.log" 2>&1 &
  xvfb=$!
  export DISPLAY=:$n
  until xwininfo -root >/dev/null 2>&1; do sleep 0.2; done
  # Another agent's server on that number would take our clicks: stop if this one did not start.
  if grep -q "Server is already active" "$work/xvfb.log" || ! kill -0 "$xvfb" 2>/dev/null; then
    echo "display :$n is someone else's" >&2
    exit 1
  fi
fi

home=$work/home
mkdir -p "$home/photos" "$home/projects/foo" "$home/.ssh"
for f in cat dog fern; do printf 'a photo\n' >"$home/photos/$f.png"; done
printf '# Foo\n' >"$home/projects/foo/README.md"
mkdir -p "$work/scripts"
sed "s#%HOME%#$home#g" "$here/access.toml" >"$work/scripts/fake.toml"

HOME=$home "$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done

HOME=$home RUST_LOG=info "$bin/x100-app" --socket "$work/data/x100d.sock" >"$work/app.log" 2>&1 &
app=$!

window() {
  for w in $(xwininfo -root -tree | grep '"x100' | awk '{print $1}'); do
    if [[ $(xprop -id "$w" _NET_WM_PID | awk '{print $3}') == "$app" ]]; then echo "$w"; fi
  done
}
until [[ -n $(window) ]]; do sleep 0.2; done
sleep 6
id=$(window)
drive() { python3 -I "$here/xtest.py" "$id" "$@"; }
shot() {
  xwd -id "$id" -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}

# A new project's first message: "@" beside "+" opens the picker on the home, photos/ opens, and
# Choose this folder names it in the box.
create_from_picker "Photos"
drive click 700 390 type 'Resize the photos in ' sleep 0.3 click 548 480 sleep 1.5
shot access-picker
drive click 560 483 sleep 1
shot access-picker-photos
drive click 620 448 sleep 1
# A second line names a folder plainly, and the message goes.
drive click 950 420 key End type 'and put them in this folder.' key shift+Return \
  type "Folder: $home/projects/foo" sleep 0.3 key Return sleep 6
# The project lead saw the photos and asked for the folder, which waits in the chat and in Needs you with
# the path, what is there, why and who asked.
shot access-request
drive click 90 31 sleep 1.5
shot access-needs
# Approved, the project lead says the folder is in its sandbox; Settings lists both grants.
drive click 239 158 sleep 4 click 56 110 sleep 1.5 click 1073 22 sleep 1.5 scroll 1000 600 30 sleep 1.5
shot access-grants
