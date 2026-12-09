here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
. "$here/lib.sh"

start_fake_app() {
  local toml=$1 root
  root=$(cd "$here/../../.." && pwd)
  [[ ${2:-} == :* ]] || { echo "usage: $(basename "$0") DISPLAY [OUT_DIR]" >&2; exit 2; }
  export DISPLAY=$2
  out=${3:-$here}
  local bin=${X100_BIN:-$root/target/debug}
  work=$(mktemp -d /tmp/x100-capture.XXXXXX)
  daemon= app=
  export X100_NO_KEYCHAIN=1 X100_GH=/nonexistent/x100-test/gh X100_GLAB=/nonexistent/x100-test/glab
  export X100_DOCKER=/nonexistent/x100-test/docker
  trap stop_fake_app EXIT
  mkdir -p "$out" "$work/scripts"
  cp "$toml" "$work/scripts/fake.toml"
  "$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
    --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
  daemon=$!
  until [[ -S $work/data/x100d.sock ]]; do sleep 0.2; done
  python3 -I "$here/run-uncontained.py" "$work/data/x100d.sock"
  RUST_LOG=info "$bin/x100-app" --socket "$work/data/x100d.sock" >"$work/app.log" 2>&1 &
  app=$!
  until [[ -n $(app_window) ]]; do
    kill -0 "$app" || exit 1
    sleep 0.2
  done
  sleep 6
  id=$(app_window)
}

stop_fake_app() {
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
  rm -rf "$work"
}

app_window() {
  local w
  for w in $(xwininfo -root -tree | grep '"x100' | awk '{print $1}'); do
    if [[ $(xprop -id "$w" _NET_WM_PID | awk '{print $3}') == "$app" ]] &&
      xwininfo -id "$w" | grep -q IsViewable; then
      echo "$w"
      return
    fi
  done
}

drive() { python3 -I "$here/xtest.py" "$id" "$@"; }

shot() {
  xwd -id "$id" -silent -out "$work/$1.xwd"
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}

tab() { drive move "$1" 24 sleep 0.4 click "$1" 24 sleep "${2:-1.5}"; }
