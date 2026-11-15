#!/usr/bin/env bash
# Starts the spike with the environment given, waits for the page and 5 seconds more, prints the
# memory of the shell, the helper and WebKit's processes, and stops what it started.
# Usage: RUN=<dir> [VAR=value ...] ./memory.sh
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
"$HERE/run.sh" & sleep 1
timeout 20 bash -c "until grep -q 'load Finished' '$RUN/out.log'; do sleep 0.2; done" || echo "page never loaded"
sleep 5
shell=$(awk '/^shell/{print $2}' "$RUN/pids")
helper=$(ps -o pid= --ppid "$shell" | head -1 | tr -d ' ')
total_pss=0; total_uss=0
for p in "$shell" "$helper" $(ps -o pid= --ppid "$helper"); do
  read -r rss pss uss < <(awk '/^Rss/{r=$2} /^Pss:/{p=$2} /^Private_(Clean|Dirty)/{u+=$2} END{print r, p, u}' "/proc/$p/smaps_rollup")
  printf '  %-16s rss %4d MiB  pss %4d MiB  uss %4d MiB\n' "$(cat /proc/$p/comm)" $((rss / 1024)) $((pss / 1024)) $((uss / 1024))
  if [ "$p" != "$shell" ]; then total_pss=$((total_pss + pss)); total_uss=$((total_uss + uss)); fi
done
echo "  helper and WebKit together: pss $((total_pss / 1024)) MiB, uss $((total_uss / 1024)) MiB"
echo quit >> "$RUN/cmds"; sleep 1.5
kill "$(awk '/^server/{print $2}' "$RUN/pids")"; wait
