# Sourced by every script here that starts x100-app, before it starts it. The app notifies the
# desktop through whatever D-Bus session bus it inherits, which on the builder's machine is their
# own desktop's: a capture must never notify it. So the app this script starts sends no desktop
# notification at all, unless the script asks for a bus of its own with private_bus.
# crates/x100-app/tests/screenshots.rs fails if a script starts x100-app without sourcing this.

export X100_DESKTOP_NOTIFICATIONS=off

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
