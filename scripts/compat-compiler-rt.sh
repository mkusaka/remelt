#!/usr/bin/env bash
# Exercise compiler-rt's __paritysi2 against an independent bit-count oracle.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/reuse-compat-rust.sh
cargo build --quiet --locked --bin remelt
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
if [[ -n ${BUILTINS_DIR:-} ]]; then BUILTINS_DIR=$(realpath "$BUILTINS_DIR"); fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
inputs=$PWD/scripts/prove-parity-input.sh
cd "$work"
BUILTINS_DIR="${BUILTINS_DIR:-}" bash "$inputs"
for level in 0 1 2 3 s z; do
    clang "-O$level" -S -emit-llvm paritysi2.c -o input.ll
    for mode in default optimized; do
        flags=()
        if [[ $mode == optimized ]]; then flags+=(--opt); fi
        id="level_${level}_$mode"
        "$remelt" emit input.ll "${flags[@]}" -o "$id.rs"
        declare_compat_module "$id" >> check.rs
        printf '("-O%s %s", %s::run),\n' "$level" "$mode" "$id" >> entries
    done
done
echo 'const CHECKS:&[(&str,Entry)]=&[' >> check.rs
cat entries >> check.rs
cat >>check.rs <<'RS'
];
type Entry = fn(&str, &[u64], u64) -> Result<u64, String>;
fn main() {
    for &(label, entry) in CHECKS {
        for i in 0..=65535u32 {
            for x in [i, !i, i.wrapping_mul(2654435761)] {
                let actual = entry("__paritysi2", &[u64::from(x)], 1000).unwrap();
                assert_eq!(actual,u64::from(x.count_ones() & 1),"{label}: {x}");
            }
        }
        println!("compiler-rt __paritysi2 {label} passed 196608 checks");
    }
}
RS
rustc --edition=2024 -Dwarnings -O -C link-arg=-fuse-ld=mold check.rs -o check
./check
