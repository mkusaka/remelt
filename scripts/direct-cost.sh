#!/usr/bin/env bash
# Compare a constant-fuel direct call and handwritten arithmetic on x86-64 Linux.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --locked --offline --bin remelt
compiler=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
cat > affine.ll <<'IR'
define i32 @affine(i32 %n) {
  %a = mul i32 %n, 5
  %b = add i32 %a, 11
  ret i32 %b
}
IR
"$compiler" emit affine.ll -o affine.rs
rustc --edition=2024 --crate-type=lib -Dwarnings -O affine.rs
cat > translated.rs <<'RS'
#![forbid(unsafe_code)]
#[inline(never)]
pub fn probe(x: u32) -> u32 {
    affine::entry_0(&[u64::from(x)], 3).unwrap() as u32
}
RS
cat > reference.rs <<'RS'
#![forbid(unsafe_code)]
#[inline(never)]
pub fn probe(x: u32) -> u32 {
    x.wrapping_mul(5).wrapping_add(11)
}
RS
for src in translated reference; do
    rustc --edition=2024 --crate-type=lib --emit=asm -O -C codegen-units=1 \
        --extern affine=libaffine.rlib "$src.rs"
    # Keep instructions only, excluding symbols, paths and compiler metadata.
    awk '/^[[:space:]]+[a-z][a-z0-9]*[[:space:]]|^[[:space:]]+[a-z][a-z0-9]*$/ {print}' "$src.s" > "$src.ops"
    grep -q 'retq' "$src.ops"
    if grep -q 'call' "$src.ops"; then echo "Unexpected call in $src" >&2; exit 1; fi
done
cmp reference.ops translated.ops
wc -c affine.rs
cat translated.ops
