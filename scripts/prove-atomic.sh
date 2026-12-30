#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cargo build --locked --offline --lib
rustc --edition=2024 -Dwarnings -C link-arg=-fuse-ld=mold proofs/atomic.rs \
  --extern "remelt=${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib" -o "$work/lower"
"$work/lower" > "$work/cases.smt2"
"${Z3:-z3}" -T:60 "$work/cases.smt2" > "$work/answers"
diff -u <(printf 'unsat\n%.0s' {1..4}) "$work/answers"
echo "1054 atomic lowerings verified"
