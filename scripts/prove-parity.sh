#!/usr/bin/env bash
# Check every bit pattern through each distinct compiler-rt parity lowering.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z ${REMELT:-} ]]; then
    cargo build --offline --locked --bin remelt
    REMELT="${CARGO_TARGET_DIR:-target}/debug/remelt"
fi
compiler=$(realpath "$REMELT")
verifier=$(command -v "${KANI:-kani}")
inputs=$PWD/scripts/prove-parity-input.sh
if [[ -n ${BUILTINS_DIR:-} ]]; then BUILTINS_DIR=$(realpath "$BUILTINS_DIR"); export BUILTINS_DIR; fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
bash "$inputs"
for level in 0 1 2 3 s z; do
    "${CLANG:-clang}" "-O$level" -S -emit-llvm paritysi2.c -o input.ll
    "$compiler" emit input.ll -o "plain$level.rs"
    "$compiler" emit input.ll --opt -o "opt$level.rs"
done
for level in 2 3 s z; do
    for mode in plain opt; do
        cmp "${mode}1.rs" "$mode$level.rs"
    done
done
cat > check.rs <<'RS'
#![forbid(unsafe_code)]
mod generated;

#[kani::proof]
#[kani::unwind(5)]
fn compiler_rt_parity() {
    let x: u32 = kani::any();
    assert_eq!(generated::run("__paritysi2", &[u64::from(x)], 1000),
               Ok(u64::from(x.count_ones() & 1)));
}
RS
for source in plain1 opt1 opt0 plain0; do
    echo "Checking $source"
    cp "$source.rs" generated.rs
    # String dispatch compares the full symbol, independently of guest loops.
    RUSTFLAGS=--edition=2024 "$verifier" --output-format terse check.rs \
        -Z unstable-options --cbmc-args --unwindset memcmp.0:14
done
