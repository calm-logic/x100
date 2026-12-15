#!/bin/sh
ssh -G "$@" >"$(dirname "$0")/resolved"
exit 255
