records=$HOME/.x100-remote
record=$records/$id
marker="x100-remote:$id;"

begin() {
  printf '\036x100:%s:start\n' "$nonce"
  printf '\036x100:%s:start\n' "$nonce" >&2
  exec 3>&1 4>&2 5<&0 >/dev/null 2>&1 </dev/null
}

finish() {
  printf '\036x100:%s:%s\n' "$nonce" "$1" >&4
  printf '\036x100:%s:%s\n' "$nonce" "$1" >&3
  exit 0
}

holder_runs() {
  holder=
  read -r holder <"$record/group" || return 1
  case $(ps -ww -o args= -p "$holder") in
    *"$marker"*) return 0 ;;
  esac
  return 1
}

ending() {
  if [ -s "$record/why" ]; then
    cat "$record/why"
  elif [ -s "$record/exit" ]; then
    echo "exit $(cat "$record/exit")"
  else
    echo unknown
  fi
}
