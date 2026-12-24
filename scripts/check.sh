#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
scope=$(scripts/check-scope.sh "${MERGE_BASE:-origin/main}")
if [[ $scope == *mobile=true* ]]; then
    scripts/time-stage.sh mobile-install npm --prefix mobile ci
    scripts/time-stage.sh mobile-typecheck npm --prefix mobile run typecheck
    scripts/time-stage.sh mobile-test npm --prefix mobile test
elif [[ $scope == *mobile=unknown* ]]; then
    echo "the mobile checks were not run: there is no git history to say whether mobile/ changed"
fi
if [[ $scope == *rust=false* ]]; then
    echo "the checks passed"
    exit
fi
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
scripts/time-stage.sh fmt cargo fmt --check
scripts/time-stage.sh build cargo build --workspace
scripts/time-stage.sh clippy cargo clippy --workspace --all-targets -- -D warnings
X100_TEST_IN_SCOPE=1 scripts/test.sh nested
echo "the checks passed"
