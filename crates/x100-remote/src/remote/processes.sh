born_of_the_machine() {
  base=1
  [ -n "$(ps -o etime= -p 1)" ] || base=$$
}

gather() {
  ours=$(LC_ALL=C ps -A -o pid= -o ppid= -o pgid= -o stat= -o etime= |
    awk -v known="$ours" -v holder="$holder" -v base="$base" -v own="$$" '
      function seconds(text, part, n) {
        n = split(text, part, /[-:]/)
        return part[n] + 60 * part[n - 1] + (n > 2 ? 3600 * part[n - 2] : 0) + (n > 3 ? 86400 * part[n - 3] : 0)
      }
      $4 !~ /^Z/ { parent[$1] = $2; group[$1] = $3; age[$1] = seconds($5) }
      END {
        if (!NR) { print known; exit }
        words = split(known, word, " ")
        for (i = 1; i <= words; i++) {
          split(word[i], was, ":")
          if (!(was[1] in age)) continue
          born = age[base] - age[was[1]]
          if (was[2] == "") was[2] = born
          if (born - was[2] <= 1 && was[2] - born <= 1) mine[was[1]] = was[2]
        }
        if ((holder in mine) || !(holder in age)) groups[holder] = 1
        do {
          more = 0
          for (pid in mine) if (group[pid] != group[own]) groups[group[pid]] = 1
          for (pid in age) {
            if ((pid in mine) || !((parent[pid] in mine) || (group[pid] in groups))) continue
            mine[pid] = age[base] - age[pid]
            more = 1
          }
        } while (more)
        for (pid in mine) printf "%s:%s ", pid, mine[pid]
      }')
}

others_are_left() {
  gather
  left=0
  for process in $ours; do
    [ "${process%%:*}" = "$holder" ] || left=$((left + 1))
  done
  [ "$left" -gt 0 ]
}

signal_the_others() {
  for process in $ours; do
    [ "${process%%:*}" = "$holder" ] || kill "-$1" "${process%%:*}"
  done
}

end_the_others() {
  others_are_left || return
  signal_the_others TERM
  for nap in 0.1 0.1 0.1 0.2 0.5 1 1 1 1; do
    sleep "$nap"
    others_are_left || return
  done
  for nap in 0.1 0.2 0.5 1 1; do
    signal_the_others KILL
    sleep "$nap"
    others_are_left || return
  done
}

write_down() {
  umask 077
  mkdir -p "$record"
  printf '%s\n' "$1" >"$record/over.new" && mv "$record/over.new" "$record/over"
}

end_it_all() {
  end_the_others
  word="over $left $1"
  write_down "$word"
  case $ours in *"$holder:"*) kill -KILL "$holder" ;; esac
}
