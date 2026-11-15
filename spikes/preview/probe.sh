#!/usr/bin/env bash
# Runs the spike's checks against a running shell (started by run.sh with the same RUN).
# Screenshots come from the Windows desktop (what the owner's screen shows), cropped to the GPUI
# window's client area so nothing else on the screen is saved.
# Usage: RUN=<dir> ./probe.sh
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
D="$HERE/target/release/drive"
export DISPLAY=:0
cd "$RUN"
WP=$(wslpath -w "$RUN")
cp "$HERE/wincap.ps1" "$HERE/winwin.ps1" "$RUN/"

cmd() { echo "$*" >> "$RUN/cmds"; }
gpui_xid() { grep -o 'gpui xid=0x[0-9a-f]*' out.log | head -1 | cut -d= -f2; }
helper_xid() { grep -o 'own_xid=0x[0-9a-f]*' out.log | head -1 | cut -d= -f2; }
mapstate() { xwininfo -id "$1" | awk -F': *' '/Map State/{print $2}'; }
wincap() {
  local X Y W H; read -r X Y W H < <("$D" origin "$(gpui_xid)")
  powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$WP\\wincap.ps1" "$X" "$Y" "$W" "$H" "$WP\\$1" > /dev/null
  echo "captured $1 from Windows at $X,$Y ${W}x$H"
}
events() { python3 -I -c 'import json,sys
for l in open(sys.argv[1]):
    e=json.loads(l)["event"]; print(e)' events.jsonl | tail -n "$1"; }

memory() {
  local shell helper
  shell=$(awk '/^shell/{print $2}' pids)
  helper=$(ps -o pid= --ppid "$shell" | head -1 | tr -d ' ')
  for p in "$shell" "$helper" $(ps -o pid= --ppid "$helper"); do
    printf '%-22s pid %-7s rss %6s KiB  pss %6s KiB\n' "$(cat /proc/$p/comm)" "$p" \
      "$(awk '/^Rss/{print $2}' /proc/$p/smaps_rollup)" "$(awk '/^Pss:/{print $2}' /proc/$p/smaps_rollup)"
  done
}

timeout 15 bash -c 'until grep -q "load Finished" out.log; do sleep 0.2; done' || { echo "page never loaded"; exit 1; }
sleep 0.5
G=$(gpui_xid); H=$(helper_xid)
echo "== geometry"
echo "gpui $G at $("$D" origin "$G")"
echo "helper $H at $("$D" origin "$H"), map state $(mapstate "$H")"
xwininfo -id "$G" -children | grep -E 'Parent|child' | sed 's/^ *//'
wincap start.png
echo "== memory after load"
memory

echo "== input"
read -r HX HY _ _ < <("$D" origin "$H")
read -r GX GY _ _ < <("$D" origin "$G")
for _ in 1 2 3; do "$D" click $((HX + 75)) $((HY + 100)); sleep 0.2; done
"$D" click $((HX + 130)) $((HY + 150)); sleep 0.3
"$D" type "hello x100"; sleep 0.3
"$D" pointer $((GX + 60)) $((GY + 300)) > /dev/null
"$D" type " out"; sleep 0.3
"$D" scroll $((HX + 300)) $((HY + 300)) 5; sleep 0.5
wincap input.png
"$D" click $((GX + 60)) $((GY + 300)); sleep 0.3
"$D" type "zz"; sleep 0.5
"$D" scroll $((HX + 300)) $((HY + 300)) -10; sleep 0.5
events 40 | grep -v -E "'(keydown|mousedown)'"
echo "(typed 'hello x100' on the page, ' out' with the pointer off the page, 'zz' after clicking the app)"

echo "== tab switch"
cmd tab chat; sleep 0.6
echo "after tab chat: helper $(mapstate "$H")"
wincap chat.png
cmd tab preview; sleep 0.6
echo "after tab preview: helper $(mapstate "$H")"

echo "== resize steps (shell send -> helper configured -> page resize event)"
: > resize.marks
for size in "1000 650" "1100 700" "1200 760" "1000 640" "900 600"; do
  cmd resize $size; sleep 0.4
done
sleep 0.5
grep -E 'SHELL .* send show|HELPER .* configured' out.log | tail -12
events 6
wincap after-resize.png

echo "== rapid resize, 30 steps 16 ms apart"
for i in $(seq 0 29); do cmd resize $((900 + i * 8)) $((600 + i * 5)); sleep 0.016; done
sleep 1
wincap rapid-end.png
"$D" origin "$H"

echo "== another X window over the panel"
read -r GX GY _ _ < <("$D" origin "$G")
xlogo -geometry 200x200+$((GX + 400))+$((GY + 200)) & LOGO=$!
sleep 1.5
wincap covered.png
kill $LOGO

echo "== move from the Windows side, as a user's drag does"
ww() { powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$WP\\winwin.ps1" "x100 preview spike" "$@" | tr -d '\r'; }
IFS=', ' read -r WL WT _ _ < <(ww rect | sed 's/.*rect=//')
read -r GX GY _ _ < <("$D" origin "$G")
echo "client area is at +$((GX - WL))+$((GY - WT)) inside the Windows window"
ww move 500 250; sleep 1
ww rect
echo "X still has gpui at $("$D" origin "$G"), helper at $("$D" origin "$H")"
read -r _ _ CW CH < <("$D" origin "$G")
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$WP\\wincap.ps1" $((500 + GX - WL)) $((250 + GY - WT)) "$CW" "$CH" "$WP\\moved.png" > /dev/null
echo "captured moved.png from Windows at the moved client area"

echo "== memory after interaction"
memory

echo "== minimise from the Windows side, then restore"
ww minimize; sleep 1
echo "X says gpui $(mapstate "$G"), helper $(mapstate "$H")"
ww restore; sleep 1
ww rect
