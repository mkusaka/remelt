#!/usr/bin/env bash
# Exercise compiler-rt's __paritysi2 against an independent bit-count oracle.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --quiet --locked --bin remelt
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
if [[ -n ${BUILTINS_DIR:-} ]]; then BUILTINS_DIR=$(realpath "$BUILTINS_DIR"); fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
cat > manifest <<'EOF'
ec5175561075845b7b16a92ad5ecdfd42a284de2736dd07e4ca7011b75c37709  int_endianness.h
b31130f10484636895daa13b91b63d47ea82b45547f29e4dd136b48a67854d30  int_lib.h
b4b768e1b2251df4c0161b4c1f120417500ff4883b7008120104d042eeb2151f  int_types.h
63d06198ab720a75c20bfd84be895c2746581b129168bae6201e7384bbb0473b  int_util.h
a41f4394c711c949d64c408de6b9e8d34836faf9f1fc624a861df3194e256be5  paritysi2.c
EOF
while read -r _ file; do
    if [[ -n ${BUILTINS_DIR:-} ]]; then
        cp "$BUILTINS_DIR/$file" "$file"
    else
        curl -fsSL --retry 2 --max-time 60 \
            "https://raw.githubusercontent.com/llvm/llvm-project/llvmorg-19.1.7/compiler-rt/lib/builtins/$file" -o "$file"
    fi
done < manifest
sha256sum --check --status manifest
for level in 0 1 2 3 s z; do
    clang "-O$level" -S -emit-llvm paritysi2.c -o input.ll
    for mode in default optimized; do
        flags=()
        if [[ $mode == optimized ]]; then flags+=(--opt); fi
        id="level_${level}_$mode"
        "$remelt" emit input.ll "${flags[@]}" -o "$id.rs"
        echo "mod $id;" >> check.rs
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
