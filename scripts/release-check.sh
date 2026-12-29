#!/usr/bin/env bash
# Linux native release check. Never copy a binary out of the temporary tree.
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
root=$(pwd -P)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
work=$(cd "$work" && pwd -P)
for tool in cargo rustc mold readelf sha256sum cmp python3; do
    command -v "$tool" >/dev/null || { echo "Missing tool: $tool" >&2; exit 1; }
done
# Snapshot the input once so both builds see exactly the same sources.
mkdir "$work/input"
cp -R Cargo.toml Cargo.lock src "$work/input/"
if find "$work/input" -type l -print -quit | grep -q .; then
    echo "Source snapshot contains a symlink" >&2
    exit 1
fi
build() {
    local dir="$work/$1"
    local out="$dir/target/release/remelt"
    mkdir -p "$dir"/{home,cargo,tmp}
    cp -R "$work/input" "$dir/source"
    local flags=(
        -C link-arg=-fuse-ld=mold
        "--remap-path-prefix=$dir/source=remelt"
        "--remap-path-prefix=$dir/target=target"
        "--remap-path-prefix=$dir/home=home"
        "--remap-path-prefix=$dir/tmp=build"
        "--remap-path-prefix=$root=remelt"
    )
    local encoded
    encoded=$(IFS=$'\x1f'; printf '%s' "${flags[*]}")
    (
        cd "$dir/source"
        # Preserve tool discovery and the loader path for relocatable toolchains.
        # Use empty per-build homes and disable automatic downloads by rustup.
        env -i PATH="$PATH" LD_LIBRARY_PATH="${LD_LIBRARY_PATH:-}" \
            HOME="$dir/home" CARGO_HOME="$dir/cargo" TMPDIR="$dir/tmp" \
            RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" RUSTUP_AUTO_INSTALL=0 \
            CARGO_ENCODED_RUSTFLAGS="$encoded" CARGO_TARGET_DIR="$dir/target" \
            CARGO_INCREMENTAL=0 CARGO_NET_OFFLINE=true LC_ALL=C TZ=UTC \
            cargo build --quiet --offline --locked --release --bin remelt
    )
    readelf -p .comment "$out" | grep -q 'mold '
    python3 - "$out" "$root" "$HOME" "$work" <<'PY'
import os
from pathlib import Path
import sys

binary = Path(sys.argv[1]).read_bytes()
for prefix in sys.argv[2:]:
    for path in (prefix, os.path.realpath(prefix)):
        if path and path != "/" and os.fsencode(path) in binary:
            sys.exit("Release binary contains a local path")
PY
    "$out" --help >/dev/null
}
build first
build second-longer-location
cmp --silent "$work/first/target/release/remelt" "$work/second-longer-location/target/release/remelt"
printf 'Release CLI matches across two offline builds (SHA-256) '
sha256sum < "$work/first/target/release/remelt" | cut -d' ' -f1
