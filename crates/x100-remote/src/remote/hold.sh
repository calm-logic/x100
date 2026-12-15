command=$1

accounts_path() {
  sleep 5 >/dev/null &
  sleeper=$!
  echo "$sleeper"
  {
    X100_SHOW='printf "\nx100-path:%s\n" "$PATH"' "$SHELL" -l -c 'exec /bin/sh -c "$X100_SHOW"'
    printf '\nx100-path:\n'
  } &
  wait "$sleeper" && printf '\nx100-path:\n'
}

first_path() {
  read -r sleeper
  while IFS= read -r line; do
    case $line in x100-path:*) break ;; esac
  done
  kill "$sleeper"
  case $line in x100-path:*) printf '%s\n' "${line#x100-path:}" ;; esac
}

trap : HUP INT QUIT ABRT ALRM TERM USR1 USR2 PIPE
[ "$(ps -o pgid= -p $$)" -eq $$ ] || exit
echo "holder $$"
found=$(accounts_path 3>&- 4>&- | first_path 3>&- 4>&-)
echo starts || exit
PATH=${found:-$PATH} /bin/sh -c " $command" >&3 2>&4 3>&- 4>&- </dev/null
echo "exit $?"
exec >/dev/null 3>&- 4>&-
trap '' HUP INT QUIT ABRT ALRM TERM USR1 USR2
command -v perl && exec perl -e 'sleep 3600' "$0" x100
exec sleep 3600
