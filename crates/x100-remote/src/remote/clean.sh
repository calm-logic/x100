begin
for record in "$records"/*; do
  id=${record##*/}
  marker="x100-remote:$id;"
  [ -d "$record" ] && [ ! -L "$record" ] || continue
  [ -n "$(find "$record" -prune -mtime "+$days")" ] || continue
  holder_runs && continue
  rm -rf -- "$record" && printf '%s\n' "$id" >&3
done
finish ok
