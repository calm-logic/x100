begin
for record in "$records"/*; do
  id=${record##*/}
  marker="x100-remote:$id;"
  [ -d "$record" ] && [ ! -L "$record" ] || continue
  [ -n "$(find "$record" -prune -mmin "+$minutes")" ] || continue
  [ -s "$record/over" ] || { read_the_table && ! x100_runs_it; } || continue
  rm -rf -- "$record" && printf '%s\n' "$id" >&3
done
finish ok
