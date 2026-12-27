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
  printf '%s\n' "$1" >>"${log:-/dev/stderr}"
  exit 255
}

options="|"
resolve=no control= config= log= port=22 user= host=
while [ $# -gt 0 ]; do
  case $1 in
    -G) resolve=yes ;;
    -F) config=$2; shift ;;
    -E) log=$2; shift ;;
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

behaviour=$(cat "$state/behaviour")
home_name=$(cat "$state/home_name")
knows_kerberos=$(cat "$state/kerberos")
if [ "$resolve" = yes ]; then
  case $behaviour in
    hangs-here) exec sleep 600 ;;
    resolves-slowly) sleep 3 ;;
  esac
  case $options$knows_kerberos in
    *"|GSSAPIKeyExchange=no|known") echo "gssapikeyexchange no" ;;
    *"|GSSAPIKeyExchange=no|unknown")
      echo "command-line: line 0: Bad configuration option: gssapikeyexchange" >&2
      exit 255
      ;;
    *"|NoHostAuthenticationForProxyCommand=no|known") echo "nohostauthenticationforproxycommand no" ;;
    *"|NoHostAuthenticationForProxyCommand=no|unknown")
      echo "command-line: line 0: Bad configuration option: nohostauthenticationforproxycommand" >&2
      exit 255
      ;;
    *"|GSSAPIKeyExchange=no|"* | *"|NoHostAuthenticationForProxyCommand=no|"*) fails_with "out of memory" ;;
  esac
  printf 'host %s\nhostname %s\nport %s\n' "$host" "$host" "$port"
  exit 0
fi
if [ -n "$control" ]; then
  echo "control $control" >>"$state/calls"
  exit 0
fi
grep -qx 'SendEnv -\*' "$config" || wrong "the config $config does not clear SendEnv"
case $log in /*) ;; *) wrong "there is no log of ssh's own words" ;; esac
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
gives LogVerbose=none
gives SetEnv=X100=1
gives GSSAPIDelegateCredentials=no
gives SessionType=default
gives StdinNull=no
gives ForkAfterAuthentication=no
gives AddKeysToAgent=no
case $options$knows_kerberos in
  *"|GSSAPIKeyExchange="*unknown) wrong "this ssh does not know GSSAPIKeyExchange" ;;
  *"|NoHostAuthenticationForProxyCommand="*unknown) wrong "this ssh does not know NoHostAuthenticationForProxyCommand" ;;
  *"|known")
    gives GSSAPIKeyExchange=no
    gives NoHostAuthenticationForProxyCommand=no
    ;;
esac

known_hosts=$(value_of UserKnownHostsFile)
log_level=$(value_of LogLevel)
case "$known_hosts|$log_level" in
  /dev/null\|VERBOSE) ;;
  /dev/null\|*) wrong "the option LogLevel=VERBOSE is missing" ;;
  *\|ERROR) ;;
  *) wrong "the option LogLevel=ERROR is missing" ;;
esac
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
printf '%s\n' "$socket" >"$state/socket"
[ -d "$(dirname "$socket")" ] || wrong "the folder of $socket is not there"

case $behaviour in
  refuses) fails_with "ssh: connect to host $host port $port: Connection refused" ;;
  no-route) fails_with "ssh: connect to host $host port $port: No route to host" ;;
  times-out) fails_with "ssh: connect to host $host port $port: Connection timed out" ;;
  turns-away)
    if [ "$log_level" = VERBOSE ]; then
      printf '%s\n' "kex_exchange_identification: Connection closed by remote host" >>"${log:-/dev/stderr}"
      printf '%s\n' "Connection closed by $host port $port" >>"${log:-/dev/stderr}"
    fi
    exit 255
    ;;
  hangs) exec sleep 600 ;;
  connects-slowly) sleep 3 ;;
esac

if ! grep -qxF "$alias $(cat "$state/host_key")" "$known_hosts"; then
  if grep -qF "$alias " "$known_hosts"; then
    echo "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @" >>"$log"
  else
    echo "No ED25519 host key is known for $alias and you have requested strict checking." >>"$log"
  fi
  fails_with "Host key verification failed."
fi
shell=/bin/sh
case $behaviour in
  no-key) fails_with "$user@$host: Permission denied (publickey,password)." ;;
  broken-shell) shell=/bin/false ;;
esac

if [ "$behaviour" = speaks-like-ssh ]; then
  echo "Host key verification failed." >&2
  exit 255
fi
echo "a line the login shell prints"
echo "a warning the login shell prints" >&2
cd "$state/$home_name" || exit 255
home=$(pwd)
there() { env -i HOME="$home" USER=standin SHELL=/bin/sh PATH="$home/../tools:$PATH" "$shell" -c "$*"; }
[ "$behaviour" = loses-link ] || { there "$@"; exit; }
link=$(mktemp -d "$state/link.XXXXXX")
mkfifo "$link/in" "$link/out" "$link/err"
exec 3<&0
there "$@" <"$link/in" >"$link/out" 2>"$link/err" 3<&- &
cat <&3 >"$link/in" &
relays=$!
cat "$link/out" 3<&- &
relays="$relays $!"
cat "$link/err" >&2 3<&- &
relays="$relays $!"
while [ -d "$link" ] && [ ! -e "$state/cut" ]; do sleep 0.1; done
kill $relays
fails_with "Connection to $host closed by remote host."
