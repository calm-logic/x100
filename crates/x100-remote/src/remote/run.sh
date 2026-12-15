on_its_own() {
  trap '' HUP INT QUIT ABRT ALRM TERM USR1 USR2 PIPE
}

listen() {
  while IFS= read -r word; do
    echo "$word" || return
  done
  while echo link; do
    sleep 1
  done
}

tick() {
  while sleep 1; do
    echo "tick $(date +%s)" || break
  done
  take_over
}

find_my_holder() {
  looked=
  { ps -A -ww -o pid= -o pgid= -o args= && echo whole; } | while read -r pid group args; do
    case "$pid $args" in
      (whole*) [ -n "$looked" ] && echo none ;;
      (*"${marker}holder $$ "*) [ "$pid" = "$group" ] && echo "$pid" && break ;;
      (*"$marker") looked=yes ;;
    esac
  done
}

take_over() {
  left=unknown
  while [ "$left" = unknown ]; do
    why=
    [ -s "$record/over" ] && read -r _ left why <"$record/over"
    [ "$left" = unknown ] || return
    holder=$(find_my_holder)
    [ "$holder" = none ] && return
    if [ -n "$holder" ]; then
      ready_to_look
      ours=$holder
      end_it_all "${why:-unwatched}"
    fi
    sleep 1 || return
  done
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
      gone)
        [ "$ours" = "$holder" ] && ours=
        if [ -n "$holder" ]; then why=unwatched; else why=no-group; fi
        ;;
    esac
    [ -z "$why" ] || return
    all_are_alive $$ $helpers || { [ -z "$holder" ] && [ "$elapsed" -lt 10 ]; } || why=unwatched
    [ -z "$holder" ] || gather
  done
}

supervise() {
  on_its_own
  ready_to_look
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
  in_its_own_group /bin/sh -c "$hold" "${marker}holder $$ " "$command" 5<&-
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
if ! read_the_table; then
  rmdir "$record"
  finish no-group
fi
case $table in *"${marker}holder"*) finish already-started ;; esac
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
