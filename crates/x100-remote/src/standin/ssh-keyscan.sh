#!/bin/sh
state=$(dirname "$0")/..
while [ $# -gt 0 ] && [ "$1" != -- ]; do shift; done
echo "keyscan $2" >>"$state/calls"
case $(cat "$state/behaviour") in
  refuses | no-route | times-out | turns-away) exit 1 ;;
  hangs) exec sleep 600 ;;
  scans-slowly) sleep 1 ;;
esac
echo "# $2:22 SSH-2.0-StandIn" >&2
echo "$2 $(cat "$state/host_key")"
