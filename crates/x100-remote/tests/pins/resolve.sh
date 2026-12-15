#!/bin/sh
[ "$1" = -G ] && exec ssh "$@"
ssh -G "$@" >"$(dirname "$0")/resolved"
exit 255
