#!/usr/bin/env bash
set -euo pipefail

if (( $# < 2 )); then
    echo 'usage: time-stage.sh stage command [args...]' >&2
    exit 2
fi

stage=$1
shift
printf 'x100 timing stage=%s started\n' "$stage" >&2
TIMEFORMAT="x100 timing stage=${stage//%/%%} elapsed_seconds=%3R"
time "$@"
