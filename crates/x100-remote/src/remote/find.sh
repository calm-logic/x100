state() {
  if [ -s "$record/over" ]; then
    cat "$record/over"
  elif read_the_table && x100_runs_it; then
    echo running
  elif [ -e "$record/barred" ]; then
    echo barred
  else
    echo unknown
  fi
}

begin
if [ "$stop" = yes ]; then
  umask 077
  mkdir -p "$records"
  mkdir "$record" && echo yes >"$record/barred"
  [ -s "$record/over" ] || echo yes >"$record/end"
  forget_the_unsent
fi
waited=0
while [ "$waited" -lt "$patience" ]; do
  now=$(state)
  case $now in
    running) [ "$stop" = yes ] || break ;;
    unknown) [ "$waited" -lt 2 ] || break ;;
    *) break ;;
  esac
  sleep 1
  waited=$((waited + 1))
done
finish "$(state)"
