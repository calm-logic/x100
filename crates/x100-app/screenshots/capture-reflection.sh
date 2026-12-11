#!/usr/bin/env bash
# The project lead reflecting by itself, in the real window, on an X display the caller names and
# owns, such as a private Xvfb: x100d on the fake clock with reflection.toml, beside this script, and
# x100-app, driven through that X server (xtest.py) and grabbed with xwd. The builder makes Shelf
# from the source list and asks for the books; once the builder's task is accepted, the project lead
# reflects on it. The shots are the Log with the reflection's report, the Log scrolled to where it
# started, the Tasks tab with its status filter cleared and the Reflection settings. Each step waits
# on the daemon's log, read through the terminal interface's commands, and each shot on a settled
# screen.
# Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume
# the app's 1400x900 window at the screen's top left, with no window manager.
#
# Usage: capture-reflection.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/fake-app.sh"
start_fake_app "$here/reflection.toml" "$@"
x100() { "$bin/x100" --socket "$work/data/x100d.sock" "$@"; }
named() { x100 projects | grep -q "Shelf"; }

create_from_picker "Shelf"
within 120 "the project Shelf" named
project=$(x100 projects | awk -F'\t' '$2 == "Shelf" { print $1 }')
request_spec "$work/projects/shelf"
drive click 700 420 sleep 0.5 type "Shelf" key shift+Return type "Keep track of the books." key Return
x100 log --project "$project" --all -f --until "Read the signals; nothing to change yet." --timeout 180 >/dev/null

tab 901
shot reflection-log
drive move 1000 500 scroll 1000 500 2
shot reflection-log-started
tab 774
click 1347 113
shot reflection-tasks
tab 1041
drive move 1000 500 scroll 1000 500 9
shot reflection-settings
