listen() {
  beats=0
  while IFS= read -r word; do
    [ "$word" = stop ] && echo stopped >"$record/end"
    beats=$((beats + 1))
    echo "$beats" >"$record/beat"
  done
  [ -e "$record/end" ] || echo link >"$record/end"
}

in_its_own_group() {
  if command -v perl; then
    PERL_BADLANG=0 perl -e 'delete $ENV{PERL_BADLANG}; setpgrp(0, 0); exec { $ARGV[0] } @ARGV; exit 127' "$@"
  elif command -v setsid; then
    setsid "$@"
  fi
}

settle_a_holder_that_was_killed() {
  if [ ! -s "$record/group" ]; then
    echo no-group >"$record/why"
    return
  fi
  echo 137 >"$record/exit"
  echo killed >"$record/end"
  read -r holder <"$record/group"
  waited=0
  while [ "$waited" -lt $((grace + 3)) ] && kill -0 "-$holder"; do
    sleep 1
    waited=$((waited + 1))
  done
}

begin
mask=$(umask)
umask 077
mkdir -p "$records"
if ! mkdir "$record"; then
  [ -d "$record" ] && finish already-started
  finish no-record
fi
umask "$mask"
case $directory in
  /*) ;;
  *) directory=./$directory ;;
esac
if ! cd "$directory"; then
  echo no-directory >"$record/why"
  finish no-directory
fi
listen <&5 3>&- 4>&- 5<&- &
in_its_own_group /bin/sh -c ": $marker
$hold" x100-remote "$command" "$record" "$limit" "$silence" "$grace" 5<&-
if [ ! -e "$record/why" ] && [ ! -e "$record/exit" ]; then
  settle_a_holder_that_was_killed
fi
finish "$(ending)"
