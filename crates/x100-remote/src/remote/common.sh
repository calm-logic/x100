records=$HOME/.x100-remote
record=$records/$id
marker="x100-remote:$id;"
newline='
'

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

forget_the_unsent() {
  echo >/dev/null
}

read_the_table() {
  table=$(ps -A -ww -o args=) || return 1
  table=$table$newline
  case $table in *'(dd ibs=1 count='*) return 0 ;; esac
  return 1
}

x100_runs_it() {
  case $table in
    *"$marker$newline"* | *"$marker"holder*) return 0 ;;
  esac
  return 1
}
