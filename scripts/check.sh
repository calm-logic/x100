#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
scripts/time-stage.sh fmt cargo fmt --check
scripts/time-stage.sh build cargo build --workspace
scripts/time-stage.sh clippy cargo clippy --workspace --all-targets -- -D warnings
X100_TEST_IN_SCOPE=1 scripts/test.sh nested
echo "the checks passed"
