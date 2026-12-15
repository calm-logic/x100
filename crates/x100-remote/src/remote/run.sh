on_its_own() {
  trap '' HUP INT QUIT ABRT ALRM TERM USR1 USR2 PIPE
}

listen() {
  while IFS= read -r word; do
    echo "$word" || return
  done
  echo link
}

tick() {
  while sleep 1; do
    echo "tick $(date +%s)" || break
  done
  take_over
}

take_over() {
  holder=$(ps -A -ww -o pid= -o pgid= -o args= | while read -r pid group args; do
    case $args in (*"$marker"holder*) [ "$pid" = "$group" ] && echo "$pid" && break ;; esac
  done)
  [ -n "$holder" ] || return
  born_of_the_machine
  ours=$holder
  end_it_all unwatched
}

in_its_own_group() {
  if command -v perl >/dev/null; then
    PERL_BADLANG=0 perl -e 'delete $ENV{PERL_BADLANG}; setpgrp(0, 0); exec { $ARGV[0] } @ARGV; exit 127' "$@"
  elif command -v setsid >/dev/null; then
    setsid "$@"
  fi
}

all_are_alive() {
  for pid in "$@"; do
    kill -0 "$pid" || return 1
  done
}

count_the_tick() {
  now=${1:-$last}
  step=$((now - last))
  last=$now
  [ "$step" -ge 1 ] || step=1
  [ "$step" -le 10 ] || step=10
  elapsed=$((elapsed + step))
  quiet=$((quiet + 1))
  if [ -e "$record/end" ]; then
    why=stopped
  elif [ "$elapsed" -ge "$limit" ]; then
    why=timeout
  elif [ "$quiet" -ge "$silence" ]; then
    why=link
  else
    why=$ended
  fi
}

hear_why_it_ends() {
  helpers= holder= ours= ended= why= elapsed=0 quiet=0 last=$(date +%s)
  while [ -z "$why" ]; do
    read -r event value || why=unwatched
    case $event in
      helper) helpers="$helpers $value" ;;
      holder) holder=$value ours=$value ;;
      starts) elapsed=0 ;;
      beat) quiet=0 ;;
      stop) why=stopped ;;
      tick) count_the_tick "$value" ;;
      exit) if [ "$value" = 141 ]; then ended="exit 141"; else why="exit $value"; fi ;;
      link) if all_are_alive $$; then why=link; else why=unwatched; fi ;;
      gone) if [ -n "$holder" ]; then why=unwatched; else why=no-group; fi ;;
    esac
    [ -z "$why" ] || return
    all_are_alive $$ $helpers || why=unwatched
    [ -z "$holder" ] || gather
  done
}

supervise() {
  on_its_own
  born_of_the_machine
  hear_why_it_ends
  if [ "$why" = no-group ]; then
    write_down no-group
    finish no-group
  fi
  end_it_all "$why"
  finish "$word"
}

start() {
  trap : HUP INT QUIT ABRT ALRM TERM USR1 USR2
  echo "helper $(exec /bin/sh -c 'echo $PPID')"
  (on_its_own; listen <&5 3>&- 4>&- 5<&-) &
  echo "helper $!"
  (on_its_own; tick 3>&- 4>&- 5<&-) &
  echo "helper $!"
  in_its_own_group /bin/sh -c "$hold" "${marker}holder" "$command" 5<&-
  echo gone
}

begin
trap : HUP INT QUIT ABRT ALRM TERM USR1 USR2
mask=$(umask)
umask 077
mkdir -p "$records"
if ! mkdir "$record"; then
  [ -e "$record/barred" ] || sleep 1
  [ -e "$record/barred" ] && finish barred
  [ -d "$record" ] && finish already-started
  finish no-record
fi
umask "$mask"
case $directory in
  /*) ;;
  *) directory=./$directory ;;
esac
if ! cd "$directory"; then
  write_down no-directory
  finish no-directory
fi
start | supervise && exit 0
finish "$(cat "$record/over" || echo unknown)"
