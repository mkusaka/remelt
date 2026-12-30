#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cargo build --locked --offline --lib
rustc --edition=2024 -Dwarnings -C link-arg=-fuse-ld=mold proofs/intrinsics.rs \
  --extern "remelt=${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib" -o "$work/lower"
"$work/lower" > "$work/cases.smt2"
"${Z3:-z3}" "-T:${REMELT_INTRINSIC_TIMEOUT:-240}" "$work/cases.smt2" > "$work/answers"
diff -u <(printf 'unsat\n%.0s' {1..128}) "$work/answers"
echo "10880 vector comparison routes, 16128 comparisons, 12064 integer intrinsic lowerings, 1088 floating sign lowerings, 432 partial comparisons, 15232 unary routes and 3808 missing lane rejections verified"
