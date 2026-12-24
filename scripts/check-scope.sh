#!/usr/bin/env bash
set -uo pipefail

cd "$(dirname "$0")/.." || exit

report() {
    printf 'rust=%s\nmobile=%s\n' "$1" "$2"
}

changed_since() {
    [[ -e .git ]] || return 1
    local git=(git -c core.quotepath=false)
    "${git[@]}" diff --name-only --no-renames "$1...HEAD" &&
        "${git[@]}" diff --name-only --no-renames HEAD &&
        "${git[@]}" ls-files --others --exclude-standard
}

if [[ ${1:-} == - ]]; then
    paths=$(cat)
elif ! paths=$(changed_since "${1:-origin/main}" 2>/dev/null); then
    report true unknown
    exit
fi

rust=false
mobile=false
while IFS= read -r path; do
    case $path in
        mobile/*) mobile=true ;;
        ?*) rust=true ;;
    esac
done <<<"$paths"
[[ $mobile == true ]] || rust=true
report "$rust" "$mobile"
