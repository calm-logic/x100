#!/bin/bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
cd "$here/../../.."
out=${1:-$here}
mkdir -p "$out"
work=$(mktemp -d /tmp/x100-zoom.XXXXXX)
mkdir -m 700 "$work/runtime"
mkdir "$work/scripts"
cp crates/x100-orch/tests/scripts/questions.toml "$work/scripts/fake.toml"
export DISPLAY=:98 XDG_RUNTIME_DIR=$work/runtime XDG_CONFIG_HOME=$work/config VK_ICD_FILENAMES=/nonexistent.json
app= daemon= xvfb=
stop() { for pid in "$app" "$daemon" "$xvfb"; do if [[ -n $pid ]]; then kill "$pid" 2>/dev/null || true; fi; done; wait 2>/dev/null || true; }
trap stop EXIT
Xvfb "$DISPLAY" -screen 0 1400x900x24 -nolisten tcp >"$work/xvfb.log" 2>&1 &
xvfb=$!
target/debug/x100d --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" --fake-harness "$PWD/target/debug/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
for _ in $(seq 100); do [[ -S $work/data/x100d.sock ]] && break; sleep .1; done
target/debug/x100-app --socket "$work/data/x100d.sock" >"$work/app.log" 2>&1 &
app=$!
printf 'Ask me three things' | target/debug/x100 --socket "$work/data/x100d.sock" new - >/dev/null
sleep 9
id=$(xwininfo -root -tree | awk '/"x100/ {print $1;exit}')
drive() { python3 -I "$here/xtest.py" "$id" "$@"; }
shot() {
  xwd -id "$id" -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
}
shot zoom-100
drive key ctrl+equal sleep 2
shot zoom-in
drive key ctrl+minus key ctrl+minus sleep 2
shot zoom-out
drive key ctrl+0 sleep 2
shot zoom-reset
