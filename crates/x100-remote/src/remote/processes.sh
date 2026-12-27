ready_to_look() {
  me=$(exec /bin/sh -c 'echo $PPID')
  base=1 tries=20 left_list=
  [ -n "$(ps -o etime= -p 1)" ] || base=$me
}

still_there() {
  case $(kill -0 "$1" 2>&1 && echo yes) in
    yes | *ermitted*) return 0 ;;
  esac
  return 1
}

leave_a_list() {
  [ "$base$knows_all" = 1yes ] || return
  list="$holder ${group:-none} $ours"
  [ "$list" = "$left_list" ] && return
  if put list "$list"; then left_list=$list; else forget_the_list; fi
}

read_list() {
  [ -s "$record/list" ] && read -r holder group ours <"$record/list" || return 1
  case $group in
    none) group= ;;
    "$holder") ;;
    *) return 1 ;;
  esac
}

forget_the_list() {
  left_list=
  printf '' >"$record/list"
}

gather() {
  if [ -n "$group" ] && ! still_there "-$group"; then
    group=
    [ -z "$left_list" ] || leave_a_list
  fi
  seen=$({ LC_ALL=C ps -A -o pid= -o ppid= -o pgid= -o stat= -o etime= && echo whole; } |
    awk -v known="$ours" -v holder="$holder" -v led="$group" -v base="$base" -v me="$me" '
      function seconds(text, part, n) {
        n = split(text, part, /[-:]/)
        return part[n] + 60 * part[n - 1] + (n > 2 ? 3600 * part[n - 2] : 0) + (n > 3 ? 86400 * part[n - 3] : 0)
      }
      $0 == "whole" { whole = 1; next }
      $1 $2 $3 !~ /^[0-9]+$/ { next }
      $4 ~ /^Z/ { dead[$1] = 1; next }
      NF != 5 || $5 !~ /^([0-9]+-)?([0-9]+:)?[0-9]+:[0-9]+$/ { next }
      { parent[$1] = $2; group[$1] = $3; age[$1] = seconds($5) }
      END {
        if (!whole || !(me in age) || !(base in age)) exit
        words = split(known, word, " ")
        for (i = 1; i <= words; i++) {
          split(word[i], was, ":")
          if (was[1] in dead) continue
          if (!(was[1] in age)) { missing = missing " " was[1]; continue }
          born = age[base] - age[was[1]]
          if (was[2] == "") was[2] = born
          if (born - was[2] <= 1 && was[2] - born <= 1) mine[was[1]] = was[2]
        }
        if ((holder in mine) || !(holder in age)) groups[led] = 1
        do {
          more = 0
          for (pid in mine) if (group[pid] != group[me]) groups[group[pid]] = 1
          for (pid in age) {
            if ((pid in mine) || !((parent[pid] in mine) || (group[pid] in groups))) continue
            mine[pid] = age[base] - age[pid]
            more = 1
          }
        } while (more)
        for (pid in mine) printf "%s:%s ", pid, mine[pid]
        print "whole" missing
      }')
  case $seen in *whole*) ;; *) return 1 ;; esac
  for pid in ${seen#*whole}; do
    still_there "$pid" && return 1
  done
  ours=${seen%%whole*}
  leave_a_list
  return 0
}

others_are_left() {
  left=unknown
  until gather; do
    tries=$((tries - 1))
    [ "$tries" -gt 0 ] || return 1
    sleep 0.5
  done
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

end_the_holder() {
  for nap in 0 0.1 0.2 0.5 1 1; do
    [ "$left" = unknown ] && return
    case " $ours" in *" $holder:"*) ;; *) return ;; esac
    kill -KILL "$holder"
    sleep "$nap"
    others_are_left
  done
  case " $ours" in *" $holder:"*) left=unknown ;; esac
}

put() {
  printf '%s\n' "$2" >"$record/$1.new" && mv "$record/$1.new" "$record/$1" && return
  forget_the_unsent
  return 1
}

write_down() {
  umask 077
  mkdir -p "$record"
  put over "$1"
}

mark_the_ending() {
  umask 077
  mkdir -p "$record"
  printf '' >"$record/ending"
}

end_it_all() {
  mark_the_ending
  if [ -z "$started" ]; then
    others_are_left
    end_the_holder
  fi
  end_the_others
  before=$left
  end_the_holder
  case $before$left in
    00 | *unknown) ;;
    0*) end_the_others ;;
  esac
  [ -n "$knows_all" ] || left=unknown
  word="over $left $1"
  write_down "$word"
  [ "$left" = unknown ] || forget_the_list
}
