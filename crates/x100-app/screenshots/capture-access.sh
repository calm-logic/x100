#!/usr/bin/env bash
# R16 in the real window, on an X display the caller names and owns, such as a private Xvfb: x100d
# on the fake clock with access.toml, beside this script, and x100-app, driven through that X server
# (xtest.py) and grabbed with xwd. The daemon and the app run with a stand-in home holding photos/
# and projects/foo, so the picker opens there and nothing of the builder's own home is shown. The
# builder types a message, types @ to open the picker (access-picker), opens photos/
# (access-picker-photos) and chooses it, and names projects/foo plainly; the project lead sees the
# photos at once and asks for the folder, which waits in the dock with the path, what is there, why
# and who asked (access-request); approved, Settings lists both grants (access-grants). It only
# takes the pictures: the daemon's side of each step is checked by `x100d/tests/access.rs` and the
# app's by `tests/access.rs`. Each step waits on the daemon, read through the terminal interface's
# commands, and each shot on a settled screen. Builds nothing: run
# `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume the app's
# 1400x900 window at the screen's top left, with no window manager.
#
# Usage: capture-access.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
[[ ${1:-} == :* ]] || { echo "usage: capture-access.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
# Short, since the daemon's socket path must fit in a Unix socket's 108 bytes.
work=$(mktemp -d /tmp/x100-ac.XXXX)
daemon= app=

stop() {
  # Only the processes this script started.
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

home=$work/home
mkdir -p "$home/photos" "$home/projects/foo" "$home/.ssh"
for f in cat dog fern; do printf 'a photo\n' >"$home/photos/$f.png"; done
printf '# Foo\n' >"$home/projects/foo/README.md"
mkdir -p "$work/scripts"
sed "s#%HOME%#$home#g" "$here/access.toml" >"$work/scripts/fake.toml"

HOME=$home "$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
within 120 "the daemon's socket" test -S "$sock"
x100() { "$bin/x100" --socket "$sock" "$@"; }
python3 -I "$here/run-uncontained.py" "$sock"

HOME=$home RUST_LOG=info "$bin/x100-app" --socket "$sock" >"$work/app.log" 2>&1 &
app=$!
app_shown

project() { x100 projects | awk -F'\t' '$2 == "Photos" { print $1 }'; }
made() { [[ -n $(project) ]]; }
listed() { x100 waiting | grep -qF "$1"; }

# A new project's first message: @ opens the picker on the home, photos/ opens, and Choose this
# folder names it in the box.
clock_runs "$sock" 1794387600000 1000 0.1
create_from_picker "Photos"
within 240 "the project" made
photos=$(project)
click 700 420
drive type 'Resize the photos in ' key at
shot access-picker
click 548 269
shot access-picker-photos
click 607 260
settled
# A second line names a folder plainly, and the message goes.
click 950 402
drive key End type 'and put them in this folder.' key shift+Return type "Folder: $home/projects/foo" key Return
# The project lead saw the photos and asked for the folder, which waits in the dock with the path,
# what is there, why and who asked.
within 480 "the request for the folder" listed "projects/foo"
x100 chat --project "$photos" -f --until "which waits for you" --timeout 120 >/dev/null
shot access-request
# Approved, the project lead says the folder is in its sandbox; Settings lists both grants.
click 239 761
x100 chat --project "$photos" -f --until "in my sandbox now" --timeout 120 >/dev/null
click 1041 24
drive move 1000 600 scroll 1000 600 30
shot access-grants
