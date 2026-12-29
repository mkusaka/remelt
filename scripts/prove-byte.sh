#!/usr/bin/env bash
# Translation validation of both complete public entry points against the
# native truth table of the exact same byte-valued LLVM function.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z ${REMELT:-} ]]; then
    cargo build --offline --locked --bin remelt
    REMELT="${CARGO_TARGET_DIR:-target}/debug/remelt"
fi
compiler=$(realpath "$REMELT")
verifier=$(command -v "${KANI:-kani}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"

cat > byte.ll <<'IR'
define zeroext i8 @evaluate(i8 zeroext %x) {
entry:
  %neg = icmp slt i8 %x, 0
  br i1 %neg, label %negative, label %positive
negative:
  %t = ashr i8 %x, 2
  %a = xor i8 %t, 85
  br label %join
positive:
  %m = mul i8 %x, 7
  %k = add i8 17, 24
  %b = sub i8 %m, %k
  br label %join
join:
  %v = phi i8 [ %a, %negative ], [ %b, %positive ]
  %r = add i8 %v, %x
  ret i8 %r
}
IR
cat > oracle.c <<'C'
#include <stdint.h>
#include <stdio.h>
extern uint8_t evaluate(uint8_t);
int main(void) {
    for (unsigned i = 0; i < 256; ++i) {
        if (putchar(evaluate((uint8_t)i)) == EOF) return 1;
    }
    return fflush(stdout) != 0;
}
C
for level in 0 2; do
    "${CLANG:-clang}" -O"$level" -fuse-ld=mold byte.ll oracle.c -o oracle
    ./oracle > "native$level.bin"
done
cmp native0.bin native2.bin
test "$(wc -c < native0.bin)" -eq 256

# The interpreter and both generated modules consume the very same source.
python3 - "$compiler" <<'CHECK'
from pathlib import Path
import subprocess
import sys

for x, expected in enumerate(Path("native0.bin").read_bytes()):
    fuel = 8 if x >= 128 else 9
    for flags in ([], ["--opt"]):
        result = subprocess.check_output([sys.argv[1], "run", "byte.ll", *flags,
                                          "--fuel", str(fuel), "--", "evaluate", str(x)],
                                         text=True, timeout=10)
        if int(result) != expected:
            raise SystemExit(f"interpreter mismatch for {x} and {flags}")
print("Byte interpreter matched native on all 256 inputs in both modes")
CHECK

"$compiler" emit byte.ll -o plain.rs
"$compiler" emit byte.ll --opt -o optimized.rs
if cmp -s plain.rs optimized.rs; then
    echo "Expected constant folding on the nonnegative path" >&2
    exit 1
fi
cat > byte.rs <<'RS'
#![forbid(unsafe_code)]
mod plain;
mod optimized;

#[kani::proof]
#[kani::unwind(12)]
fn byte_translation_matches_native() {
    let input: u64 = kani::any();
    let fuel: u64 = kani::any();
    let x = input as u8;
    let oracle: &[u8; 256] = include_bytes!("native0.bin");
    let native = oracle[usize::from(x)];
    let (base, cost) = if (x as i8) < 0 {
        (((x as i8 >> 2) as u8) ^ 85, 8)
    } else {
        (x.wrapping_mul(7).wrapping_sub(41), 9)
    };
    assert_eq!(native, base.wrapping_add(x));
    let expected = (fuel >= cost).then_some(u64::from(native));
    assert_eq!(plain::run("evaluate", &[input], fuel).ok(), expected);
    assert_eq!(optimized::run("evaluate", &[input], fuel).ok(), expected);
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse byte.rs
