#!/bin/sh
set -eu

usage="usage: scripts/linux-helpers.sh [debug|release] [OUT]

Builds the Linux x100d-sandbox and x100-orchestrate in a Rust container of the
pinned toolchain and puts them in OUT, by default target/PROFILE/linux, where a
daemon built with that profile looks for them. A daemon on macOS or another
non-Linux host gives these to its container sandboxes instead of its own builds."

case "${1:-release}" in
  debug) profile=debug flag= ;;
  release) profile=release flag=--release ;;
  *) echo "$usage" >&2; exit 2 ;;
esac

here=$(cd "$(dirname "$0")/.." && pwd)
toolchain=$(sed -n 's/^channel = "\(.*\)"$/\1/p' "$here/rust-toolchain.toml")
out=${2:-$here/target/$profile/linux}
mkdir -p "$out"
out=$(cd "$out" && pwd)

docker run --rm \
  -v "$here:/src:ro" \
  -v "$out:/out" \
  -v x100-linux-target:/target \
  -v x100-linux-cargo:/usr/local/cargo/registry \
  -w /src \
  -e CARGO_TARGET_DIR=/target \
  "rust:$toolchain-bookworm" \
  sh -c "cargo build $flag --locked -p x100d -p x100-orchestrate --bin x100d-sandbox --bin x100-orchestrate \
    && cp /target/$profile/x100d-sandbox /target/$profile/x100-orchestrate /out/"

echo "$out/x100d-sandbox"
echo "$out/x100-orchestrate"
