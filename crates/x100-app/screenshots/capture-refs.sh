#!/usr/bin/env bash
# A table comment and its full task-title tooltip in the real app on a private Xvfb. The long
# title belongs only to this disposable Fernleaf fixture. Builds nothing; build x100d, x100-app
# and x100-tui binaries first. Usage: capture-refs.sh [OUTPUT_DIR] [DISPLAY]
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
bin=$root/target/debug
out=${1:-$here}
export DISPLAY=${2:-:97}
work=$(mktemp -d /tmp/x100-refs.XXXXXX)
mkdir -p "$out" "$work/scripts"
mkdir -m 700 "$work/runtime"
export XDG_RUNTIME_DIR=$work/runtime VK_ICD_FILENAMES=/nonexistent.json
xvfb= daemon= app=
stop() {
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  [[ -n $xvfb ]] && kill "$xvfb" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT
cp "$root/crates/x100-orch/tests/scripts/fernleaf.toml" "$work/scripts/fake.toml"
python3 -I - "$work/scripts/fake.toml" <<'PY'
import sys
p = sys.argv[1]
s = open(p).read().replace('title = "Build the API"',
    'title = "Build the API with complete task timeline and diagnostics"')
open(p, 'w').write(s)
PY
Xvfb "$DISPLAY" -screen 0 1400x900x24 -nolisten tcp >"$work/xvfb.log" 2>&1 &
xvfb=$!
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" \
  --scripts-dir "$work/scripts" --fake-harness "$bin/x100d-fake-harness" \
  --fake-clock 1794387600000 --seed 7 >"$work/daemon.log" 2>&1 &
daemon=$!
for _ in $(seq 100); do [[ -S $work/data/x100d.sock ]] && break; sleep .1; done
"$bin/x100-app" --socket "$work/data/x100d.sock" >"$work/app.log" 2>&1 &
app=$!
project=$(printf 'Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.' |
  "$bin/x100" --socket "$work/data/x100d.sock" new -)
sleep 9
python3 -I "$here/refs-comment.py" "$work/data/x100d.sock" "$project"
id=$(xwininfo -root -tree | awk '/"x100/ {print $1;exit}')
drive() { python3 -I "$here/xtest.py" "$id" "$@"; }
shot() {
  xwd -id "$id" -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
}
drive click 60 65 sleep 2 click 766 24 sleep 2 click 758 155 sleep 2
shot refs-table
drive move 850 471 sleep 2
shot refs-table-tooltip
drive click 850 471 sleep 2
shot refs-task-opened
drive click 890 24 sleep 2
shot refs-log
