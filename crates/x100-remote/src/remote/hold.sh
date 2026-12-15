command=$1 record=$2 limit=$3 silence=$4 grace=$5

end_the_group() {
  if [ ! -e "$record/termed" ]; then
    echo yes >"$record/termed"
    kill -TERM 0
  fi
  waited=0
  while [ "$waited" -lt "$grace" ] && "$@"; do
    sleep 1
    waited=$((waited + 1))
  done
  kill -KILL 0
}

watch() {
  trap : HUP INT TERM
  ticks=0 quiet=0 heard= why=
  while [ -z "$why" ]; do
    sleep 1
    ticks=$((ticks + 1))
    quiet=$((quiet + 1))
    beat=
    read -r beat <"$record/beat"
    [ "$beat" = "$heard" ] || quiet=0
    heard=$beat
    if [ -s "$record/end" ]; then
      read -r why <"$record/end"
    elif [ "$ticks" -ge "$limit" ]; then
      why=timeout
    elif [ "$quiet" -ge "$silence" ]; then
      why=link
    fi
  done
  [ -e "$record/exit" ] || echo "$why" >"$record/why"
  end_the_group true
}

others_are_left() {
  ps -A -o pid= -o ppid= -o pgid= -o stat= >"$record/ps"
  while read -r pid parent group state; do
    [ "$group" = $$ ] || continue
    [ "$pid" = $$ ] && continue
    [ "$parent" = $$ ] && continue
    [ "$parent" = "$watcher" ] && continue
    case $state in Z*) continue ;; esac
    return 0
  done <"$record/ps"
  return 1
}

trap : HUP INT TERM
if ! [ $(ps -o pgid= -p $$) -eq $$ ]; then
  echo no-group >"$record/why"
  exit
fi
echo $$ >"$record/group"
watch 3>&- 4>&- &
watcher=$!
/bin/sh -c "$command" >&3 2>&4 3>&- 4>&- </dev/null
code=$?
[ "$code" = 141 ] && sleep 1
if [ "$code" = 141 ] && [ -s "$record/end" ]; then
  cat "$record/end" >"$record/why"
fi
if [ ! -e "$record/why" ]; then
  echo "$code" >"$record/exit"
fi
others_are_left && end_the_group others_are_left
kill -KILL 0
