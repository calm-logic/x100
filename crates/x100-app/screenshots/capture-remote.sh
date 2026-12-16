#!/usr/bin/env bash
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
[[ ${1:-} == :* ]] || { echo "usage: capture-remote.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
work=$(mktemp -d /tmp/x100-remote.XXXXXX)
daemon= app=

stop() {
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

standin=$here/../../x100-remote/src/standin
mac=$work/mac
mkdir -p "$mac/bin" "$mac/home/fernleaf" "$mac/tools" "$work/scripts"
ln -s "$standin/ssh.sh" "$mac/bin/ssh"
ln -s "$standin/ssh-keyscan.sh" "$mac/bin/ssh-keyscan"
printf reachable >"$mac/behaviour"
printf known >"$mac/kerberos"
python3 -I -c 'import base64, os
print("ssh-ed25519", base64.b64encode(b"\0\0\0\x0bssh-ed25519\0\0\0\x20" + os.urandom(32)).decode(), end="")' >"$mac/host_key"
cat >"$mac/tools/swift" <<'TOOL'
#!/bin/sh
echo "Building for debugging..." >&2
echo "Test Suite 'WaitlistTests' started"
sleep 1
echo "Test Case 'testJoin' passed (0.012 seconds)"
echo "Test Case 'testJoinTwice' passed (0.009 seconds)"
echo "Executed 2 tests, with 0 failures"
TOOL
chmod +x "$mac/tools/swift"

cp "$here/remote.toml" "$work/scripts/fake.toml"
X100_SSH_PROGRAMS=$mac/bin "$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" \
  --scripts-dir "$work/scripts" --fake-harness "$bin/x100d-fake-harness" >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
within 120 "the daemon's socket" test -S "$sock"
x100() { "$bin/x100" --socket "$sock" "$@"; }
python3 -I "$here/run-uncontained.py" "$sock"

project=$(x100 new --name "Fernleaf")
request_spec "$work/projects/fernleaf"
fingerprint=$(x100 machines scan mac-mini | grep -o 'SHA256:[A-Za-z0-9+/=]*' | head -1)
x100 machines add mac mac-mini --fingerprint "$fingerprint"
x100 environments add mac-staging --machine mac --purpose staging --workdir '~/fernleaf' --project "$project"
x100 send --project "$project" "TEST ON THE MAC" >/dev/null

held() { [[ -n $(x100 actions --project "$project") ]]; }
within 480 "the held command" held
x100 actions --project "$project"
action=$(x100 actions --project "$project" | head -1 | cut -f1)

RUST_LOG=info "$bin/x100-app" --socket "$sock" >>"$work/app.log" 2>&1 &
app=$!
app_shown
drawn() {
  grab drawn
  (($(gzip -c "$work/drawn.xwd" | wc -c) > $1))
}
within 240 "the project's chat" drawn 14000
click 142 "$(project_row_y "$project")"
within 240 "the held command's card" drawn 20000
shot remote-approval

x100 approve "$action" --project "$project"
passed() { x100 log --project "$project" --all | grep -q "exit code 0"; }
within 240 "the end of the command" passed
reported() { x100 chat --project "$project" | grep -q "passed"; }
within 240 "the lead's answer" reported
sleep 3
click 1354 16
sleep 3
for row in 763 734 734; do
  click 1140 "$row"
  sleep 3
done
shot remote-finished
