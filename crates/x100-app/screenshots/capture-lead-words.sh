#!/usr/bin/env bash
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
