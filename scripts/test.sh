#!/usr/bin/env bash
set -uo pipefail

cd "$(dirname "$0")/.." || exit
export TMPDIR=/tmp
if [[ $(uname -s) == Linux && ${X100_TEST_IN_SCOPE:-0} != 1 ]]; then
    exec systemd-run --user --scope --collect env X100_TEST_IN_SCOPE=1 bash scripts/test.sh "$@"
fi

# Folders scripts/test-tmpfs.sh left on tmpfs when a test was killed outright.
find /dev/shm -maxdepth 1 -name 'x100-test.*' -mmin +1440 -exec rm -rf -- {} + 2>/dev/null

profile=default
case ${1:-} in
    default|bench|ci) profile=$1; shift ;;
esac

workspace=()
doctests=false
if (( $# == 0 )); then
    workspace=(--workspace)
    if [[ $profile == default ]]; then
        doctests=true
    fi
elif [[ $1 == -- ]]; then
    shift
fi

target=${CARGO_TARGET_DIR:-target}
report=$target/nextest/$profile/junit.xml
rm -f -- "$report" || exit

status=0
cargo nextest run --profile "$profile" "${workspace[@]}" "$@" || status=$?
if [[ -f $report ]]; then
    python3 scripts/test-summary.py "$report" || exit
elif (( status == 0 )); then
    echo "Missing nextest report at $report" >&2
    exit 1
fi
if "$doctests"; then
    cargo test --workspace --doc || status=$?
fi
exit "$status"
