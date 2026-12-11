#!/usr/bin/env bash
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/fake-app.sh"
start_fake_app "$here/../../x100-orch/tests/scripts/fernleaf.toml" "$@"

shot project-sources
drive click 530 534 sleep 3
shot project-providers
drive key BackSpace key Return type "Fernleaf" key Return sleep 3
brief_spec "$work/projects/fernleaf"
drive click 700 420 type "hi" key Return sleep 5
shot new-project-hi

drive click 380 820 type "Launch Fernleaf" key shift+Return \
  type "A landing page for Fernleaf, a plant shop, with a waitlist." sleep 2
shot brief
drive key Return sleep 20
shot named
drive click 617 207 sleep 2
shot team
drive move 680 131 sleep 0.4 click 680 131 sleep 3
shot agent

drive click 230 586 sleep 0.5 click 380 820 type "Forest greens." key Return sleep 8
shot answered

tab 710 3
shot specs
tab 773
shot tasks
tab 840
shot budget
tab 962
shot preview
tab 1040
shot settings
drive move 1000 500 sleep 0.3 scroll 1000 500 40 sleep 1
shot credentials
tab 900
shot log
