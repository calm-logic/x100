#!/usr/bin/env bash
# What the project lead writes, drawn once as its message, in the real window, on an X display the caller
# names and owns, such as a private Xvfb: x100d on the fake clock with lead-words.toml, beside this script,
# and x100-app, driven through that X server (xtest.py) and grabbed with xwd. The builder asks a question
# and the project lead answers it (lead-words-answer); it asks for a job the builder must approve
# (lead-words-approval); the builder approves and the project lead, with nothing to say, writes nothing, then
# asks a question with options (lead-words-question). Each step waits on the daemon, read through the
# terminal interface's commands, and each shot on a settled screen.
# Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Coordinates assume the
# app's 1400x900 window at the screen's top left, with no window manager.
#
# Usage: capture-lead-words.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/fake-app.sh"
start_fake_app "$here/lead-words.toml" "$@"
x100() { "$bin/x100" --socket "$work/data/x100d.sock" "$@"; }
named() { x100 projects | grep -q "Fern Shop"; }
answered() { x100 chat --project "$project" | grep -qF -- "$1"; }
held() { [[ -n $(x100 actions --project "$project") ]]; }
asked() { x100 waiting | grep -q "Question"; }

create_from_picker "Fern Shop"
within 120 "the project Fern Shop" named
project=$(x100 projects | awk -F'\t' '$2 == "Fern Shop" { print $1 }')
clock_runs "$work/data/x100d.sock" 1794387600000 1000 0.1

x100 send --project "$project" "Where does the shop name show?" >/dev/null
within 240 "the answer" answered "one edit changes both"
shot lead-words-answer

x100 send --project "$project" "Check the stock every five minutes, please." >/dev/null
within 240 "the held job" held
within 240 "the words about it" answered "once you approve it"
shot lead-words-approval

x100 approve "$(x100 actions --project "$project" | head -1 | cut -f1)" --project "$project" >/dev/null
x100 send --project "$project" "Pick a palette with me." >/dev/null
within 240 "the question" asked
shot lead-words-question
x100 chat --project "$project"
clock_stops
