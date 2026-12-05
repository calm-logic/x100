#!/usr/bin/env bash
# A nextest wrapper (see .config/nextest.toml): runs one test with TMPDIR in its own folder on a
# tmpfs, where the host has one with room. The stores sync every commit, and on WSL2's disk a sync
# costs milliseconds, so a test that writes thousands of events spends minutes waiting for the disk
# and none of that is what it checks. The sync calls still happen, so the code under test is the
# same; only the medium is memory. Anywhere else (macOS, a host with no tmpfs) the test runs as it
# was started.
set -u

dir=/dev/shm
free_kb() { df -Pk -- "$1" 2>/dev/null | awk 'NR == 2 { print $4 }'; }

if [[ -d $dir && -w $dir && $(stat -f -c %T -- "$dir" 2>/dev/null) == tmpfs ]] &&
    (( $(free_kb "$dir") >= 4 * 1024 * 1024 )); then
    own=$(mktemp -d "$dir/x100-test.XXXXXX") || exec "$@"
    trap 'rm -rf -- "$own"' EXIT
    # Ended by the signal nextest sends a test that is too slow: pass it on, then clean up.
    trap 'kill -TERM "$child" 2>/dev/null' TERM INT
    TMPDIR=$own "$@" &
    child=$!
    wait "$child"
    status=$?
    # A signal's trap interrupts the first wait: wait again for the child's real end.
    while kill -0 "$child" 2>/dev/null; do wait "$child"; status=$?; done
    exit "$status"
fi
exec "$@"
