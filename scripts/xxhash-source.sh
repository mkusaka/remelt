#!/usr/bin/env bash
# Shared setup for both xxHash clients, sourced from the repository root.
if [[ -n ${XXHASH_ARCHIVE:-} ]]; then XXHASH_ARCHIVE=$(realpath "$XXHASH_ARCHIVE"); fi
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
if [[ -n ${XXHASH_ARCHIVE:-} ]]; then
    cp "$XXHASH_ARCHIVE" source.tar.gz
else
    curl -fsSL --retry 2 --max-time 60 \
        https://codeload.github.com/Cyan4973/xxHash/tar.gz/refs/tags/v0.8.3 -o source.tar.gz
fi
echo 'aae608dfe8213dfd05d909a57718ef82f30722c392344583d3f39050c7f29a80  source.tar.gz' | sha256sum -c --status
tar -xzf source.tar.gz
cd xxHash-0.8.3
"$CLANG" -O2 -S -emit-llvm xxhash.c -o linked.ll
"$remelt" check linked.ll
"$CLANG" -O2 -c xxhash.c -o native.o

# The caller supplies oracle.c and a Rust compare function on standard input.
run_xxhash() {
    cat > compare.rs
    "$CLANG" -O2 -fuse-ld=mold oracle.c native.o -o native
    ./native > answers
    local args=()
    if [[ $1 == --interpret ]]; then
        args=(--extern "remelt=$library")
        cat > probe.rs <<'RS'
#![forbid(unsafe_code)]
use remelt::interpreter::RegionArg;
fn main() {
    let mut m = remelt::parser::parse(&std::fs::read_to_string("linked.ll").unwrap()).unwrap();
    for optimized in [false, true] {
        if optimized {
            remelt::opt::promote(&mut m);
            remelt::opt::narrow_unsigned(&mut m);
            remelt::opt::fold(&mut m);
        }
        compare(|name, data, args, fuel| remelt::interpreter::run_with_region(&m, name, data, args, fuel));
    }
}
RS
    else
        if [[ $1 == --opt ]]; then args=(--opt); fi
        "$remelt" emit linked.ll "${args[@]}" -o probe.rs
        echo 'fn main() { compare(run_with_region); }' >> probe.rs
        args=()
    fi
    cat compare.rs >>probe.rs
    rustc --edition=2024 -Dwarnings -C codegen-units=16 -C link-arg=-fuse-ld=mold "${args[@]}" probe.rs -o probe
    ./probe
}
