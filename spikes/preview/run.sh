#!/usr/bin/env bash
# Starts the page server and the shell. Commands for the shell are appended to $RUN/cmds; pids go
# to $RUN/pids so that only these processes are stopped afterwards.
# Usage: RUN=<dir> PREVIEW_MODE=reparent|override ./run.sh
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
: > "$RUN/cmds"; : > "$RUN/out.log"; : > "$RUN/events.jsonl"; echo "runsh $$" > "$RUN/pids"
python3 -I "$HERE/page/serve.py" 47311 "$RUN/events.jsonl" & echo "server $!" >> "$RUN/pids"
sleep 0.5
tail -f "$RUN/cmds" | env -u WAYLAND_DISPLAY DISPLAY=:0 PREVIEW_HELPER="$HERE/target/release/webview" \
  PREVIEW_URL="${PREVIEW_URL:-http://127.0.0.1:47311/}" "$HERE/target/release/shell" > "$RUN/out.log" 2>&1 &
echo "shell $!" >> "$RUN/pids"
wait
