#!/usr/bin/env bash
# The builder's chat pick kept by the daemon (T-005, PRD-83), in the real window, on an X display
# the caller names and owns, such as a private Xvfb: x100d on the fake clock with chat-pick.toml,
# beside this script, and x100-app, recorded with ffmpeg as chat-pick.gif and captured with xwd.
# The builder starts a project from the app on Auto; an outside agent sends through x100-mcp with
# fake-dear at High picked, and the app's picker follows; the app is closed and opened again and
# the picker still shows the pick; the agent sends with `model: auto` and the picker shows Auto.
# Each step waits on the daemon, read through the terminal interface's commands, or on a settled
# screen.
# Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui -p x100-mcp --bins` first.
# Coordinates assume the app's 1400x900 window at the screen's top left, with no window manager.
# Where llvmpipe's Vulkan draws nothing on Xvfb (an agent's sandbox), set
# VK_ICD_FILENAMES=/nonexistent.json so the app draws with OpenGL instead.
#
# Usage: capture-chat-pick.sh DISPLAY [OUT_DIR]   (e.g. :93; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
[[ ${1:-} == :* ]] || { echo "usage: capture-chat-pick.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
work=$(mktemp -d /tmp/x100-pick.XXXXXX)
daemon= app= recorder=

stop() {
  # Only the processes this script started.
  [[ -n $recorder ]] && kill -INT "$recorder" 2>/dev/null || true
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts"
cp "$here/chat-pick.toml" "$work/scripts/fake.toml"
"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
within 120 "the daemon's socket" test -S "$sock"
python3 -I "$here/run-uncontained.py" "$sock"
x100() { "$bin/x100" --socket "$sock" "$@"; }
send() { python3 -I "$here/mcp-send.py" "$bin/x100-mcp" "$sock" "$@" >>"$work/mcp.log"; }

open_app() {
  RUST_LOG=info "$bin/x100-app" --socket "$sock" >>"$work/app.log" 2>&1 &
  app=$!
  app_shown
}

ffmpeg -loglevel error -y -f x11grab -video_size 1400x900 -framerate 10 -i "$DISPLAY+0,0" \
  -pix_fmt yuv420p "$work/chat-pick.mp4" </dev/null &
recorder=$!
open_app
# The builder starts the project on Auto.
create_from_picker "Farm"
request_spec "$work/projects/farm"
has_project() { [[ -n $(x100 projects) ]]; }
within 120 "the project" has_project
settled
click 700 420
drive type "Set up the farm." key Return
project=$(x100 projects | head -1 | cut -f1)
x100 chat --project "$project" -f --until "Set up." --timeout 30 >/dev/null
shot chat-pick-auto
# An outside agent picks fake-dear at High over MCP; the picker follows.
send "$project" "ping one" fake-dear high
x100 chat --project "$project" -f --until "Pong." --timeout 30 >/dev/null
shot chat-pick-picked
# The app closes and opens again: the pick is the daemon's, and still shows.
kill "$app"
wait "$app" 2>/dev/null || true
app=
open_app
shot chat-pick-after-restart
# Back to Auto over MCP.
send "$project" "ping two" auto
x100 log --project "$project" --all -f --until "back to Auto" --timeout 60 >/dev/null
shot chat-pick-back-to-auto
x100 log --project "$project" --all | grep -E "Picked|back to Auto" >"$out/chat-pick-log.txt" || true

kill -INT "$recorder"
wait "$recorder" 2>/dev/null || true
recorder=
ffmpeg -loglevel error -y -i "$work/chat-pick.mp4" \
  -vf "fps=3,scale=700:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=64:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle" \
  "$out/chat-pick.gif"
echo "captured $out/chat-pick.gif"
