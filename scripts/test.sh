#!/usr/bin/env bash
set -uo pipefail

cd "$(dirname "$0")/.." || exit
export TMPDIR=/tmp
if [[ $(uname -s) == Linux && ${X100_TEST_IN_SCOPE:-0} != 1 ]]; then
    if systemd-run --user --scope --collect --quiet true 2>/dev/null; then
        exec systemd-run --user --scope --collect env X100_TEST_IN_SCOPE=1 bash scripts/test.sh "$@"
    fi
    if [[ -z ${CARGO_TARGET_DIR:-} ]] && (( ${#PWD} > 69 )); then
        export CARGO_TARGET_DIR=$HOME/target
    fi
fi

# Folders scripts/test-tmpfs.sh left on tmpfs when a test was killed outright.
find /dev/shm -maxdepth 1 -name 'x100-test.*' -mmin +1440 -exec rm -rf -- {} + 2>/dev/null

profile=default
case ${1:-} in
    default|bench|ci) profile=$1; shift ;;
esac

where=${1:-}
packages=(--workspace)
for given in "$@"; do
    [[ $given == -p || $given == --package || $given == -p* || $given == --package=* ]] && packages=()
done
case $where in
    nested) shift; set -- ${packages[@]+"${packages[@]}"} -E "default() and not ($(<scripts/host-only.filter))" "$@" ;;
    host) shift; set -- ${packages[@]+"${packages[@]}"} -E "default() and ($(<scripts/host-only.filter))" "$@" ;;
    *) where= ;;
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

report=target/nextest/$profile/junit.xml
rm -f -- "$report" || exit

status=0
if "$doctests" || [[ $where == nested && ${#packages[@]} -gt 0 ]]; then
    scripts/time-stage.sh doc-tests cargo test --workspace --doc || status=$?
fi
scripts/time-stage.sh nextest cargo nextest run --profile "$profile" ${workspace[@]+"${workspace[@]}"} "$@" || status=$?
if [[ -f $report ]]; then
    python3 scripts/test-summary.py "$report" || exit
elif (( status == 0 )); then
    echo "Missing nextest report at $report" >&2
    exit 1
fi
exit "$status"
