#!/usr/bin/env bash
# The window's notice when the daemon it follows goes away, then is another build, then is back,
# on an X display the caller names and owns, such as a private Xvfb: x100d on the fake clock with
# activity.toml, beside this script, a first message that makes a project and starts a turn
# (stale-up.png), then the daemon stopped (stale-lost.png), the socket answered as the build of
# 2026-11-14 answers a hello (stale-other-build.png), and the daemon of this build started again on
# the same data (stale-back.png). Recorded with ffmpeg as stale.gif. The first shot waits on the
# daemon's task list and each later one on the window changing from the shot before, then on a
# settled screen. Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first.
# Where llvmpipe's Vulkan draws nothing on Xvfb (an agent's sandbox), set
# VK_ICD_FILENAMES=/nonexistent.json.
#
# Usage: capture-stale.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
[[ ${1:-} == :* ]] || { echo "usage: capture-stale.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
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
    --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >>"$work/daemon.log" 2>&1 &
  daemon=$!
  within 120 "the daemon's socket" test -S "$sock"
}
grab_shown() { grab shown; }
moved_on() {
  grab now
  (($(cmp -l "$work/shown.xwd" "$work/now.xwd" | wc -l) > 10 * caret))
}
notice() {
  within 120 "$1" moved_on
  shot "$2"
  grab_shown
}

mkdir -p "$work/scripts"
cp "$here/activity.toml" "$work/scripts/fake.toml"
sock=$work/data/x100d.sock
start_daemon
x100() { "$bin/x100" --socket "$sock" "$@"; }

RUST_LOG=info "$bin/x100-app" --socket "$sock" >"$work/app.log" 2>&1 &
app=$!
app_shown

ffmpeg -loglevel error -y -f x11grab -video_size 1400x900 -framerate 10 -i "$DISPLAY+0,0" \
  -pix_fmt yuv420p "$work/stale.mp4" </dev/null &
recorder=$!
create_from_picker "Turns"
listed() { [[ -n $(x100 projects) ]]; }
within 120 "the project" listed
project=$(x100 projects | head -1 | cut -f1)
request_spec "$work/projects/turns"
settled
click 700 420
drive type "Review the turns." key Return
raised() { x100 tasks --project "$project" | grep -qF "Review the turns"; }
within 240 "the task" raised
shot stale-up
grab_shown

# The daemon stops.
kill -TERM "$daemon"
wait "$daemon" 2>/dev/null || true
daemon=
notice "the notice of a lost daemon" stale-lost

# Another build takes the socket: it answers a hello as the build of 2026-11-14 did.
python3 -I - "$sock" <<'PY' &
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
notice "the notice of another build" stale-other-build

# The daemon of this build is back on the same data.
kill "$other"
wait "$other" 2>/dev/null || true
other=
rm -f "$sock"
start_daemon
notice "the notice gone" stale-back

kill -INT "$recorder"
wait "$recorder" 2>/dev/null || true
recorder=
ffmpeg -loglevel error -y -i "$work/stale.mp4" \
  -vf "fps=3,scale=700:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=48:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle" \
  "$out/stale.gif"
echo "captured $out/stale.gif"
