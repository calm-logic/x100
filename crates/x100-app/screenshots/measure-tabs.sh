#!/usr/bin/env bash
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
[[ ${1:-} == :* ]] || { echo "usage: measure-tabs.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$(mktemp -d /tmp/x100-measure-shots.XXXXXX)}
work=$(mktemp -d /tmp/x100-measure.XXXXXX)
lines=${MEASURE_LINES:-1000}
daemon= app=

end_app() {
  [[ -z $app ]] || { kill "$app" 2>/dev/null || true; wait "$app" 2>/dev/null || true; }
  app=
}

stop() {
  end_app
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts" "$work/measured/src"
cp "$here/previews.toml" "$work/scripts/fake.toml"
for n in $(seq -w 1 30); do
  for l in $(seq "$lines"); do echo "pub fn plant_${n}_$l(light: usize) -> usize { light * $l + 1 }"; done \
    >"$work/measured/src/file_$n.rs"
done

"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
within 120 "the daemon's socket" test -S "$sock"
python3 -I "$here/run-uncontained.py" "$sock"
project=$("$bin/x100" --socket "$sock" new --dir "$work/measured")
git -C "$work/measured" add -A
git -C "$work/measured" diff --cached --quiet ||
  git -C "$work/measured" -c user.name=Builder -c user.email=b@example.invalid commit -qm "Files to measure"
"$bin/x100" --socket "$sock" send --project "$project" "Hello" >/dev/null
"$bin/x100" --socket "$sock" log --project "$project" --all -f --until "Noted." --timeout 120 >/dev/null

tabs_file() {
  mkdir -p "$XDG_CONFIG_HOME/x100/tabs"
  python3 -I - "$project" "$1" >"$XDG_CONFIG_HOME/x100/tabs/$project.json" <<'PY'
import json
import sys

project, files = sys.argv[1], int(sys.argv[2])
core = ["agents", "specs", "tasks", "budget", "log", "preview", "infra", "settings"]
tabs = [{"core": {"tab": t, "closed": t != "agents"}} for t in core]
for n in range(1, files + 1):
    found = {"path": f"src/file_{n:02}.rs", "from": {"at": "main"}}
    tabs.append({"item": {"file": {"repo": {"project": project, "found": found, "at": None}}}})
print(json.dumps({"tabs": tabs, "shown": 0}))
PY
}

memory() { awk -v what="$1:" '$1 == what { print int($2 / 1024) }' "/proc/$app/status"; }
ticks() { awk '{ print $14 + $15 }' "/proc/$app/stat"; }
spent() {
  local before
  before=$(ticks)
  "$@" >/dev/null
  echo $((($(ticks) - before) * 1000 / $(getconf CLK_TCK)))
}

moving=()
for _ in $(seq 50); do moving+=(move 900 45 move 900 400); done

printf 'tabs\tshown\trun\tanon_mb\trss_mb\tidle_cpu_ms_20s\tmoving_cpu_ms_100_moves\n'
measure() {
  local files=$1 visited=$2 run=$3
  tabs_file "$files"
  RUST_LOG=info "$bin/x100-app" --socket "$sock" >"$work/app.log" 2>&1 &
  app=$!
  app_shown
  click 640 15
  for _ in $(seq "$visited"); do
    drive key ctrl+Tab sleep 0.1
    settled
  done
  grab "last-$files-$visited"
  ((visited == 0)) || drive key ctrl+Tab
  settled
  app_answers
  grab "home-$files-$visited"
  (($(grep -o '"item"' "$XDG_CONFIG_HOME/x100/tabs/$project.json" | wc -l) == files)) ||
    refuse "the app does not hold $files file tabs"
  for shot in last home; do
    ffmpeg -loglevel error -y -i "$work/$shot-$files-$visited.xwd" "$out/$shot-$files-$visited.png"
  done
  sleep 5
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$files" "$visited" "$run" "$(memory RssAnon)" "$(memory VmRSS)" \
    "$(spent sleep 20)" "$(spent drive "${moving[@]}")"
  end_app
}
for run in $(seq "${MEASURE_RUNS:-3}"); do
  measure 0 0 "$run"
  measure 10 0 "$run"
  measure 10 10 "$run"
  measure 30 30 "$run"
done
