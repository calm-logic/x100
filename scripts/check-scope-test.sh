#!/usr/bin/env bash
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
failed=0

expect() {
    local name=$1 want="rust=$2 mobile=$3" got
    shift 3
    got=$("$@" | paste -sd' ' -)
    if [[ $got == "$want" ]]; then
        echo "ok   $name"
        return
    fi
    echo "FAIL $name: wanted $want, got $got"
    failed=1
}

listed() {
    printf '%s\n' "$@" | "$here/check-scope.sh" -
}

expect 'mobile only' false true listed mobile/App.tsx mobile/package.json
expect 'rust only' true false listed crates/x100-core/src/lib.rs
expect 'docs only' true false listed docs/STATUS.md
expect 'both' true true listed mobile/App.tsx Cargo.lock
expect 'a folder that only starts with mobile' true false listed mobile-notes/a.md
expect 'no paths' true false listed ''

repo=$work/repo
mkdir -p "$repo/scripts" "$repo/mobile" "$repo/crates"
cp "$here/check-scope.sh" "$repo/scripts/"
in_repo() {
    git -C "$repo" -c user.name=test -c user.email=test@example.invalid -c commit.gpgsign=false "$@"
}
in_repo init -q
echo one >"$repo/mobile/app.ts"
echo two >"$repo/crates/lib.rs"
in_repo add -A
in_repo commit -qm base
in_repo branch base
scope() {
    "$repo/scripts/check-scope.sh" "${1:-base}"
}

expect 'nothing changed' true false scope
echo more >>"$repo/mobile/app.ts"
expect 'an uncommitted mobile edit' false true scope
in_repo commit -qam mobile
expect 'a committed mobile edit' false true scope
echo new >"$repo/crates/new.rs"
expect 'an untracked rust file beside it' true true scope
rm "$repo/crates/new.rs"
in_repo mv crates/lib.rs mobile/lib.rs
in_repo commit -qm move
expect 'a file moved out of the rust tree' true true scope
expect 'a base that does not exist' true unknown scope no-such-ref
rm -rf "$repo/.git"
expect 'a copy with no git history' true unknown scope

exit "$failed"
