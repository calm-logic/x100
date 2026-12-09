#!/usr/bin/env bash
# A reused run and the delegation bounds, in the real window, on an X display the caller names and
# owns, such as a private Xvfb: x100d on the fake clock with reuse.toml, beside this script, and
# x100-app, captured with xwd. The shots:
#   reuse-team        the Team tab, with Docs's second run marked as continuing its first
#   reuse-settings    the project's Settings, scrolled to Delegation depth and Open children per run
# Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first, or name the
# folder of those programs in X100_BIN. Coordinates assume the app's 1400x900 window at the
# screen's top left, with no window manager.
#
# Usage: capture-reuse.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-reuse.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=${X100_BIN:-$root/target/debug}
work=$(mktemp -d /tmp/x100-reuse.XXXXXX)
daemon= app=

stop() {
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts" "$out"
cp "$here/reuse.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
until [[ -S $sock ]]; do sleep 0.2; done
x100() { "$bin/x100" --socket "$sock" "$@"; }
python3 -I "$here/run-uncontained.py" "$sock"

window() {
  for w in $(xwininfo -root -tree | grep '"x100' | awk '{print $1}'); do
    if [[ $(xprop -id "$w" _NET_WM_PID | awk '{print $3}') == "$app" ]] &&
      xwininfo -id "$w" | grep -q IsViewable; then
      echo "$w"
      return
    fi
  done
}
project=$(x100 new --name "Fernleaf")
brief_spec "$work/projects/fernleaf"
RUST_LOG=info "$bin/x100-app" --socket "$sock" >>"$work/app.log" 2>&1 &
app=$!
until [[ -n $(window) ]]; do sleep 0.2; done
sleep 7
id=$(window)
drive() { python3 -I "$here/xtest.py" "$id" "$@"; }
shot() {
  xwd -root -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}

x100 send --project "$project" $'Please.\nWRITE THE DOCS' >/dev/null
sleep "${REUSE_SETTLE:-25}"
docs=$(python3 -I "$here/run-of.py" "$sock" "$project" Docs)
x100 send --project "$project" $'Next.\nAND THE NEW ROUTE\nRun: '"$docs" >/dev/null
sleep "${REUSE_SETTLE:-25}"
shot reuse-team
drive move 1029 24 sleep 0.4 click 1029 24 sleep 1.5
drive move 1000 500 sleep 0.3 scroll 1000 500 "${REUSE_SCROLL:-3}" sleep 1
shot reuse-settings
