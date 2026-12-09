#!/usr/bin/env bash
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/fake-app.sh"
start_fake_app "$here/reflection.toml" "$@"

create_from_picker "Climb"
request_spec "$work/projects/climb"
drive click 700 420 sleep 0.5 type "Climb" key shift+Return type "Raise the number in score.txt." key Return sleep 14

tab 1029
drive click 1240 670 sleep 0.3 type "echo 5" click 1315 795 sleep 0.3 type "5" sleep 0.5 \
  move 1000 500 scroll 1000 500 3 sleep 1
sleep "${SETTLE:-45}"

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
drive move 1000 500 scroll 1000 500 12 sleep 1
shot reflection-settings
