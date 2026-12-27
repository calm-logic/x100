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
  forget_the_unsent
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
  started=yes left=unknown why= knows_all= holder=
  read_list && knows_all=yes
  while [ "$left" = unknown ]; do
    [ -s "$record/over" ] && read -r _ left why <"$record/over"
    [ "$left" = unknown ] || return
    ready_to_look
    if [ -n "$knows_all" ]; then
      base=1
    else
      holder=$(find_my_holder) ours=$holder group=$holder
    fi
    [ "$holder" = none ] && return
    [ -z "$holder" ] || end_it_all "${why:-unwatched}"
    sleep 1 || return
  done
}

in_its_own_group() {
  if command -v perl >/dev/null; then
    PERL_BADLANG=0 perl -e 'delete $ENV{PERL_BADLANG}; setpgrp(0, 0); exec { $ARGV[0] } @ARGV; exit 127' "$@" 5<&-
  elif command -v setsid >/dev/null; then
    setsid "$@" 5<&-
  fi
}

all_are_alive() {
  for pid in "$@"; do
    kill -0 "$pid" || return 1
  done
}

it_ends_by() {
  why=${why:-$1}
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
    it_ends_by stopped
  elif [ -n "$started" ] && [ "$elapsed" -ge "$limit" ]; then
    it_ends_by timeout
  elif [ "$quiet" -ge "$silence" ]; then
    it_ends_by link
  else
    it_ends_by "$ended"
  fi
}

hear_why_it_ends() {
  helpers= holder= ours= group= ended= why= started= knows_all= elapsed=0 quiet=0 last=$(date +%s)
  until [ -n "$why" ] && [ -n "$holder" ]; do
    if ! read -r event value; then
      it_ends_by unwatched
      return
    fi
    case $event in
      helper) helpers="$helpers $value" ;;
      holder) holder=$value ours=$value group=$value knows_all=yes ;;
      starts) elapsed=0 started=yes ;;
      beat) quiet=0 ;;
      stop) it_ends_by stopped ;;
      tick) count_the_tick "$value" ;;
      exit) if [ "$value" = 141 ]; then ended="exit 141"; else it_ends_by "exit $value"; fi ;;
      link) if all_are_alive $$; then it_ends_by link; else it_ends_by unwatched; fi ;;
      gone)
        if [ -z "$holder" ]; then
          why=no-group
          return
        fi
        [ "$ours" = "$holder" ] && ours=
        it_ends_by unwatched
        ;;
    esac
    if ! all_are_alive $$ $helpers; then
      [ -n "$holder" ] || [ "$elapsed" -ge 10 ] || continue
      it_ends_by unwatched
      return
    fi
    [ -z "$holder" ] || [ -n "$why" ] || gather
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
  trap : HUP INT QUIT ABRT ALRM TERM USR1 USR2 PIPE
  echo "helper $(exec /bin/sh -c 'echo $PPID')"
  (on_its_own; exec 3>&- 4>&- <&5 5<&-; listen) &
  echo "helper $!"
  (on_its_own; exec 3>&- 4>&- 5<&-; tick) &
  ticker=$!
  echo "helper $ticker"
  in_its_own_group /bin/sh -c "$hold" "${marker}holder $$ " "$command"
  echo gone || wait "$ticker"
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
fi
if ! read_the_table; then
  rmdir "$record"
  finish unchecked
fi
case $table in *"${marker}holder"*) finish already-started ;; esac
[ -e "$record/ending" ] && finish already-started
[ -d "$record" ] || finish no-record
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
