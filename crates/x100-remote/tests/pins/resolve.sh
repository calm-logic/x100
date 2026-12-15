#!/bin/sh
[ "$1" = -G ] && exec ssh "$@"
[ "$3" = -E ] || exit 2
printf '%s.hosts' "$4" >"$(dirname "$0")/pin"
cmp -s "$4.hosts" "$(dirname "$4")/known_hosts" || exit 3
ssh -G "$@" >"$(dirname "$0")/resolved"
exit 255
