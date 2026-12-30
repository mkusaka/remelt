#!/usr/bin/env bash
# Shared setup for both libpng compatibility clients, sourced from the repo root.
source scripts/zlib-source.sh
source scripts/compare-guest.sh
: "${CLANG:=clang}"
: "${LLVM_LINK:=llvm-link}"
: "${OPT:=opt}"
case ${1:-} in
    --all) modes=(--interpret --whole --opt);;
    --interpret|--whole|--opt) modes=("$1");;
    *) echo 'Use --all, --interpret, --whole or --opt' >&2; exit 2;;
esac
if [[ -n ${LIBPNG_ARCHIVE:-} ]]; then LIBPNG_ARCHIVE=$(realpath "$LIBPNG_ARCHIVE"); fi
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
extract_zlib_source
if [[ -n ${LIBPNG_ARCHIVE:-} ]]; then
    cp "$LIBPNG_ARCHIVE" source.tar.gz
else
    curl -fsSL --retry 2 --max-time 60 \
        https://codeload.github.com/pnggroup/libpng/tar.gz/refs/tags/v1.6.55 -o source.tar.gz
fi
echo '71a2c5b1218f60c4c6d2f1954c7eb20132156cae90bdb90b566c24db002782a6  source.tar.gz' | sha256sum -c --status
tar -xzf source.tar.gz
