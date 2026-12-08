#!/usr/bin/env bash
# The window's notice when the daemon it follows goes away, then is another build, then is back,
# on an X display the caller names and owns, such as a private Xvfb: x100d on the fake clock with
# activity.toml, beside this script, a first message that makes a project, then the daemon stopped
# (stale-lost.png), the socket answered as the build of 2026-11-14 answers a hello
# (stale-other-build.png), and the daemon of this build started again on the same data
# (stale-back.png). Recorded with ffmpeg as stale.gif. Builds nothing: run
# `cargo build -p x100d -p x100-app -p x100-tui --bins` first. Where llvmpipe's Vulkan draws
# nothing on Xvfb (an agent's sandbox), set VK_ICD_FILENAMES=/nonexistent.json.
#
# Usage: capture-stale.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
root=$(cd "$here/../../.." && pwd)
[[ ${1:-} == :* ]] || { echo "usage: capture-stale.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
bin=$root/target/debug
work=$(mktemp -d /tmp/x100-stale.XXXXXX)
daemon= app= recorder= other=

stop() {
  # Only the processes this script started.
  [[ -n $recorder ]] && kill -INT "$recorder" 2>/dev/null || true
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  [[ -n $other ]] && kill "$other" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

start_daemon() {
  "$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
    --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 --seed 7 >>"$work/daemon.log" 2>&1 &
  daemon=$!
  until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done
}

mkdir -p "$work/scripts"
cp "$here/activity.toml" "$work/scripts/fake.toml"
start_daemon
x100() { "$bin/x100" --socket "$work/data/x100d.sock" "$@"; }

RUST_LOG=info "$bin/x100-app" --socket "$work/data/x100d.sock" >"$work/app.log" 2>&1 &
app=$!

window() {
  for w in $(xwininfo -root -tree | grep '"x100' | awk '{print $1}'); do
    if [[ $(xprop -id "$w" _NET_WM_PID | awk '{print $3}') == "$app" ]] &&
      xwininfo -id "$w" | grep -q IsViewable; then
      echo "$w"
      return
    fi
  done
}
until [[ -n $(window) ]]; do sleep 0.2; done
sleep 7
id=$(window)
drive() { python3 -I "$here/xtest.py" "$id" "$@"; }
shot() {
  xwd -id "$id" -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}

ffmpeg -loglevel error -y -f x11grab -video_size 1400x900 -framerate 10 -i "$DISPLAY+0,0" \
  -pix_fmt yuv420p "$work/stale.mp4" </dev/null &
recorder=$!
create_from_picker "Review"
request_spec "$work/projects/review"
drive click 700 420 sleep 0.5 type "Review the turns." sleep 0.4 key Return
for _ in $(seq 60); do [[ -n $(x100 projects) ]] && break; sleep 0.5; done
sleep 3
shot stale-up

# The daemon stops.
kill -TERM "$daemon"
wait "$daemon" 2>/dev/null || true
daemon=
sleep 3
shot stale-lost

# Another build takes the socket: it answers a hello as the build of 2026-11-14 did.
python3 -I - "$work/data/x100d.sock" <<'PY' &
import json, socket, sys
s = socket.socket(socket.AF_UNIX)
s.bind(sys.argv[1])
s.listen()
while True:
    c, _ = s.accept()
    line = c.makefile().readline()
    if line:
        rid = json.loads(line)["id"]
        c.sendall((json.dumps({"jsonrpc": "2.0", "id": rid, "result": {"daemon": "0.0.0", "protocol": 1}}) + "\n").encode())
    c.close()
PY
other=$!
sleep 4
shot stale-other-build

# The daemon of this build is back on the same data.
kill "$other"
wait "$other" 2>/dev/null || true
other=
rm -f "$work/data/x100d.sock"
start_daemon
sleep 4
shot stale-back

kill -INT "$recorder"
wait "$recorder" 2>/dev/null || true
recorder=
ffmpeg -loglevel error -y -i "$work/stale.mp4" \
  -vf "fps=3,scale=700:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=48:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle" \
  "$out/stale.gif"
echo "captured $out/stale.gif"
