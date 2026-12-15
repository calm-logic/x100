state() {
  if holder_runs; then
    echo running
  else
    ending
  fi
}

begin
[ -d "$record" ] || finish unknown
if [ "$stop" = yes ] && holder_runs && [ ! -e "$record/end" ]; then
  echo stopped >"$record/end"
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
