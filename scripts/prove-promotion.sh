#!/usr/bin/env bash
# Check two disjoint private slots against a pure reference.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z ${REMELT:-} ]]; then
    cargo build --locked --bin remelt
    REMELT="${CARGO_TARGET_DIR:-target}/debug/remelt"
fi
compiler=$(realpath "$REMELT")
verifier=$(command -v "${KANI:-kani}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
cat > local.ll <<'IR'
define i32 @local(i32 %x, i32 %y) {
  %p = alloca i32
  %q = alloca i32
  store i32 %x, ptr %p
  store i32 %y, ptr %q
  %a = load i32, ptr %p
  store i32 %y, ptr %p
  %b = load i32, ptr %q
  %c = load i32, ptr %p
  %d = xor i32 %a, %b
  %e = add i32 %d, %c
  ret i32 %e
}
IR
"$compiler" emit local.ll -o plain.rs
"$compiler" emit local.ll --opt -o optimized.rs
test "$(grep -c ' = m.alloc(4)' plain.rs)" = 2
if grep -Fq ' = m.alloc(' optimized.rs; then
    echo "Expected promotion of both slots" >&2
    exit 1
fi
cat >> optimized.rs <<'RS'

#[kani::proof]
#[kani::unwind(12)]
fn disjoint_local_slots() {
    let x: u32 = kani::any();
    let y: u32 = kani::any();
    let fuel: u64 = kani::any();
    let expected = (fuel >= 11).then_some(u64::from((x ^ y).wrapping_add(y)));
    let args = [u64::from(x), u64::from(y)];
    assert_eq!(entry_0(&args, fuel).ok(), expected);
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse optimized.rs
cat > compare.rs <<'RS'
#![forbid(unsafe_code)]
mod plain;
mod optimized;
fn main() {
    for x in 0..=255u32 {
        for y in 0..=255u32 {
            let x = x.wrapping_mul(0x01010101);
            let y = y.wrapping_mul(0x01010101);
            let args = [u64::from(x), u64::from(y)];
            for fuel in [10, 11] {
                let expected = if fuel < 11 { Err("out of fuel".to_owned()) }
                    else { Ok(u64::from((x ^ y).wrapping_add(y))) };
                assert_eq!(plain::run("local", &args, fuel), expected);
                assert_eq!(optimized::run("local", &args, fuel), expected);
            }
        }
    }
}
RS
# Compile again without verifier attributes.
sed -i '/^#\[kani::proof\]/,$d' optimized.rs
rustc --edition=2024 -Dwarnings -C link-arg=-fuse-ld=mold compare.rs
./compare
