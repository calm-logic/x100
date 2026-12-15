#!/bin/sh
here=$(dirname "$0")
state=$here/..

wrong() {
  echo "stand-in ssh: $1" >&2
  echo "$1" >>"$state/wrong"
  exit 64
}

gives() {
  case "$options" in
    *"|$1|"*) ;;
    *) wrong "the option $1 is missing" ;;
  esac
}

value_of() {
  rest=${options#*"|$1="}
  [ "$rest" = "$options" ] && wrong "the option $1 is missing"
  rest=${rest%%"|"*}
  case $rest in
    '"'*'"') rest=${rest#?} rest=${rest%?} ;;
  esac
  printf '%s\n' "$rest" | sed 's/%%/%/g'
}

fails_with() {
  printf '%s\n' "$1" >&2
  exit 255
}

options="|"
resolve=no control= port=22 user= host=
while [ $# -gt 0 ]; do
  case $1 in
    -G) resolve=yes ;;
    -F) shift ;;
    -O) control=$2; shift ;;
    -o) options="$options$2|"; shift ;;
    -p) port=$2; shift ;;
    -l) user=$2; shift ;;
    --) shift; host=$1; shift; break ;;
    *) wrong "the argument $1 is not one x100 gives" ;;
  esac
  shift
done
[ -n "$host" ] || wrong "there is no host after --"

if [ "$resolve" = yes ]; then
  printf 'host %s\nhostname %s\nport %s\n' "$host" "$host" "$port"
  exit 0
fi
if [ -n "$control" ]; then
  echo "control $control" >>"$state/calls"
  exit 0
fi
echo "session $user@$host:$port" >>"$state/calls"

gives BatchMode=yes
gives StrictHostKeyChecking=yes
gives GlobalKnownHostsFile=/dev/null
gives KnownHostsCommand=none
gives VerifyHostKeyDNS=no
gives NoHostAuthenticationForLocalhost=no
gives UpdateHostKeys=no
gives ControlMaster=auto
gives ControlPersist=600
gives ClearAllForwardings=yes
gives ForwardAgent=no
gives ForwardX11=no
gives ForwardX11Trusted=no
gives Tunnel=no
gives PermitLocalCommand=no
gives RemoteCommand=none
gives RequestTTY=no
gives ServerAliveInterval=15
gives ServerAliveCountMax=3
gives ConnectTimeout=10
gives LogLevel=ERROR

known_hosts=$(value_of UserKnownHostsFile)
socket=$(value_of ControlPath)
alias=$(value_of HostKeyAlias)
case $known_hosts in
  */.ssh/*) wrong "the known hosts are not x100's own: $known_hosts" ;;
  /*) ;;
  *) wrong "the known hosts are not an absolute path: $known_hosts" ;;
esac
case $socket in
  *%C) socket=${socket%%%C}0123456789012345678901234567890123456789 ;;
  *) wrong "the control path does not tell connections apart: $socket" ;;
esac
[ "${#socket}" -le 86 ] || wrong "the control path is ${#socket} long: $socket"
[ -d "$(dirname "$socket")" ] || wrong "the folder of $socket is not there"

case $(cat "$state/behaviour") in
  refuses) fails_with "ssh: connect to host $host port $port: Connection refused" ;;
  no-route) fails_with "ssh: connect to host $host port $port: No route to host" ;;
  times-out) fails_with "ssh: connect to host $host port $port: Connection timed out" ;;
  hangs) exec sleep 600 ;;
esac

if ! grep -qxF "$alias $(cat "$state/host_key")" "$known_hosts"; then
  if grep -qF "$alias " "$known_hosts"; then
    echo "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @" >&2
  else
    echo "No ED25519 host key is known for $alias and you have requested strict checking." >&2
  fi
  fails_with "Host key verification failed."
fi
shell=/bin/sh
case $(cat "$state/behaviour") in
  no-key) fails_with "$user@$host: Permission denied (publickey,password)." ;;
  broken-shell) shell=/bin/false ;;
esac

echo "a line the login shell prints"
echo "a warning the login shell prints" >&2
cd "$state/home" || exit 255
home=$(pwd)
env -i HOME="$home" USER=standin PATH="$PATH" "$shell" -c "$*"
