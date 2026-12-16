#!/usr/bin/env bash
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
[[ ${1:-} == :* ]] || { echo "usage: measure-startup.sh DISPLAY [RUNS]" >&2; exit 2; }
export DISPLAY=$1
runs=${2:-5}
work=$(mktemp -d /tmp/x100-startup.XXXXXX)
daemon= app=

stop() {
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts"
cp "$here/conversations.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
within 120 "the daemon's socket" test -S "$sock"
x100() { "$bin/x100" --socket "$sock" "$@"; }
python3 -I "$here/run-uncontained.py" "$sock"

project=$(x100 new --name Meadow)
x100 send --project "$project" Opening >/dev/null
x100 chat --project "$project" -f --until "that direction" --timeout 30 >/dev/null
ticks() { local now; read -r now _ </proc/uptime; echo "${now/./}"; }
echo "Work folder $work"
echo "Run   Project window (ms)   Message observed (ms)"
for ((i=1; i<=runs; i++)); do
  probe="zz$i"
  start=$(ticks)
  RUST_LOG=x100::startup=info "$bin/x100-app" --socket "$sock" >"$work/app-$i.log" 2>&1 &
  app=$!
  id=
  while [[ -z $id ]]; do
    sleep 0.01
    kill -0 "$app"
    (( $(ticks) - start < 1000 )) || refuse "no project window"
    id=$(xwininfo -root -tree | awk '/"x100 .*Meadow/ {print $1; exit}')
  done
  [[ $(xprop -id "$id" _NET_WM_PID | awk '{print $3}') == "$app" ]] || refuse "unexpected app"
  shown_at=$(ticks)
  drive type "$probe" key Return
  x100 chat --project "$project" -f --until "$probe" --timeout 10 >/dev/null
  sent=$(ticks)
  printf "%3d %21d %23d\n" "$i" "$(((shown_at-start)*10))" "$(((sent-start)*10))"
  kill "$app"
  wait "$app" || true
  app=
done
