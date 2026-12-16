# Sourced by every script here that starts x100-app, before it starts it. The app notifies the
# desktop through whatever D-Bus session bus it inherits, which on the builder's machine is their
# own desktop's: a capture must never notify it. So the app this script starts sends no desktop
# notification at all, unless the script asks for a bus of its own with private_bus.
# crates/x100-app/tests/screenshots.rs fails if a script starts x100-app without sourcing this.

export X100_DESKTOP_NOTIFICATIONS=off
XDG_CONFIG_HOME=$(mktemp -d "${TMPDIR:-/tmp}/x100-home.XXXXXX")
export XDG_CONFIG_HOME XDG_DATA_HOME=$XDG_CONFIG_HOME/data

# The programs a script starts: X100_BIN names their folder, else the build's debug folder.
bin=${X100_BIN:-${CARGO_TARGET_DIR:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)/target}/debug}

x100_bus=

# A D-Bus session bus of this script's own, started here and stopped by its pid with
# stop_private_bus, on which the app's notifications show and nowhere else. A notification
# service the bus activates draws on the script's own display: the bus starts without the caller's
# Wayland display, which such a service would otherwise prefer to the script's X display.
private_bus() {
  local address
  read -r address x100_bus < <(
    env -u WAYLAND_DISPLAY dbus-daemon --session --fork --print-address=1 --print-pid=1 | paste -sd' '
  )
  export DBUS_SESSION_BUS_ADDRESS=$address
  unset X100_DESKTOP_NOTIFICATIONS
}

# Stops the private bus and what it started, by pid, if there is one.
stop_private_bus() {
  [[ -n $x100_bus ]] || return 0
  local child
  for child in $(pgrep -P "$x100_bus" || true); do kill "$child" 2>/dev/null || true; done
  kill "$x100_bus" 2>/dev/null || true
}


# A fresh window focuses the source list. Enter selects New project, then submits its name.
create_from_picker() {
  drive key Return sleep 0.2 type "$1" key Return sleep 2
}

spec_file() {
  local dir=$1 path=$2 text=$3
  until git -C "$dir" rev-parse -q --verify HEAD >/dev/null 2>&1; do sleep 0.2; done
  mkdir -p "$dir/$(dirname "$path")"
  printf '%s' "$text" >"$dir/$path"
  git -C "$dir" add "$path"
  git -C "$dir" -c user.name=Builder -c user.email=b@example.invalid commit -qm "${4:-The spec}"
}

request_spec() {
  spec_file "$1" specs/request.md $'# Request\n\n## Request\nWhat the builder asked for.\n'
}

brief_spec() {
  spec_file "$1" specs/brief.md $'# Brief\n\n## Launch\nA waitlist page for Fernleaf, a plant shop.\n'
}

# Drives the app's window and waits on it, each wait on a condition: within retries a check, and a
# screen is settled once two grabs differ by no more than a caret. They read $app, the app's pid,
# $id, its window (app_shown sets it), $work, the script's own folder, and $out, where PNGs go.
within() {
  local limit=$1 what=$2
  shift 2
  for _ in $(seq "$limit"); do
    "$@" && return
    sleep 0.25
  done
  echo "$(basename "$0"): $what never happened" >&2
  exit 1
}

refuse() {
  echo "$(basename "$0"): $1" >&2
  exit 1
}

window() {
  local w
  for w in $(xwininfo -root -tree | grep '"x100' | awk '{print $1}'); do
    if [[ $(xprop -id "$w" _NET_WM_PID | awk '{print $3}') == "$app" ]] &&
      xwininfo -id "$w" | grep -q IsViewable; then
      echo "$w"
      return
    fi
  done
}

shown() { [[ -n $(window) ]]; }

app_shown() {
  within 240 "the app's window" shown
  settled
  app_answers
  id=$(window)
}

app_answers() {
  [[ -f $work/app.log ]] || refuse "the app's log is not at $work/app.log"
  kill -0 "$app" 2>/dev/null || refuse "the app ended: $(tail -3 "$work/app.log")"
  ! grep '^x100-app: ' "$work/app.log" >&2 || refuse "the app does not show this daemon"
}

grab() { xwd -root -silent -out "$work/$1.xwd"; }

caret=400
alike() { [[ -f $1 ]] && (($(cmp -l "$1" "$2" | wc -l) < caret)); }

same() {
  grab settle
  local found=0
  alike "$work/before.xwd" "$work/settle.xwd" || found=1
  mv "$work/settle.xwd" "$work/before.xwd"
  return "$found"
}

settled() {
  rm -f "$work/before.xwd"
  within 480 "a settled screen" same
}

drive() { python3 -I "$here/xtest.py" "$id" "$@"; }

taken=()
shot() {
  local earlier
  settled
  app_answers
  grab "$1"
  for earlier in ${taken[@]+"${taken[@]}"}; do
    ! alike "$work/$earlier.xwd" "$work/$1.xwd" || refuse "$1 shows the same as $earlier"
  done
  taken+=("$1")
  ffmpeg -loglevel error -y -i "$work/$1.xwd" "$out/$1.png"
  echo "captured $out/$1.png"
}

click() {
  drive move "$1" "$2"
  settled
  drive click "$1" "$2"
}

clock_runs() {
  python3 -I "$here/clock.py" "$1" "$2" "$3" "$4" "$work/clock.stop" >"$work/clock.log" 2>&1 &
  clock=$!
}

clock_stops() {
  touch "$work/clock.stop"
  wait "$clock" || { echo "the clock stopped early: $(cat "$work/clock.log")" >&2; exit 1; }
}

project_row_y() {
  local row
  row=$(x100 projects | cut -f1 | grep -nxF "$1" | cut -d: -f1)
  echo $((68 + 34 * (row - 1)))
}
