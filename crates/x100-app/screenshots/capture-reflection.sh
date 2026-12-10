#!/usr/bin/env bash
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/fake-app.sh"
start_fake_app "$here/reflection.toml" "$@"

create_from_picker "Shelf"
request_spec "$work/projects/shelf"
drive click 700 420 sleep 0.5 type "Shelf" key shift+Return type "Keep track of the books." key Return
sleep "${SETTLE:-30}"

tab 637
drive move 1385 63 sleep 0.4 click 1385 63 sleep 2 click 617 135 sleep 1.5
shot reflection-project-lead
tab 889
shot reflection-log
drive move 1000 500 scroll 1000 500 2 sleep 1
shot reflection-log-started
tab 762
shot reflection-tasks
tab 1029
drive move 1000 500 scroll 1000 500 9 sleep 1
shot reflection-settings
