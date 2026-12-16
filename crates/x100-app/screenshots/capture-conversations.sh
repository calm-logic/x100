#!/usr/bin/env bash
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
[[ ${1:-} == :* ]] || { echo "usage: capture-conversations.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
work=$(mktemp -d /tmp/x100-chats.XXXXXX)
daemon= app= movie=

stop() {
  [[ -n $movie ]] && kill -INT "$movie" 2>/dev/null || true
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

ffmpeg -nostdin -loglevel error -y -f x11grab -framerate 10 -video_size 1400x900 -i "$DISPLAY" -c:v ffv1 "$work/chat.mkv" &
movie=$!
RUST_LOG=info "$bin/x100-app" --socket "$sock" >>"$work/app.log" 2>&1 &
app=$!
app_shown
drive key Return
shot project-name
drive type Meadow key Return
listed() { [[ -n $(x100 projects) ]]; }
within 120 "the new project" listed
project=$(x100 projects | head -1 | cut -f1)
dir=$work/projects/meadow
spec_file "$dir" brand/palette.md $'# Palette\n\nBlue, cream and slate.\n' "Choose the coastal palette"
spec_file "$dir" brand/studies.md $'# Brand studies\n\n## Coast\n\nDeep blue links and a cream background.\n\n## Forest\n\nLeaf green links and a white background.\n' "Compare coast and forest for the brand"
x100 send --project "$project" "Launch checklist"
x100 chat --project "$project" -f --until "same project board" --timeout 60
x100 conversations --project "$project"
settled
click 83 128
shot agent-conversation
click 111 67
drive type "Brand direction" key Return
x100 chat --project "$project" -f --until "blue palette" --timeout 60
settled
click 473 702
shot conversations

click 653 51
shot folder-picker
click 623 73
shot git-history
click 985 15
click 682 73
shot git-commit
click 940 340
for _ in {1..7}; do drive key ctrl+w sleep 0.12; done
shot chat-full

sleep 1
kill -INT "$movie"
wait "$movie" || [[ $? == 255 ]]
movie=
ffmpeg -nostdin -loglevel error -y -i "$work/chat.mkv" -vf "fps=8,scale=1120:-1:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse=dither=bayer" "$out/project-chats.gif"
