#!/usr/bin/env bash
# Verify the emitted entry with and without unsigned range optimization.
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
cat > shift.ll <<'IR'
define i8 @bounded(i8 %x, i8 %amount, i1 %protect) {
  %wide = zext i8 %x to i16
  %fits = icmp ult i16 %wide, 256
  %shifted = shl i8 %x, %amount
  %large = icmp uge i8 %amount, 8
  %skip = and i1 %protect, %large
  %picked = select i1 %skip, i8 113, i8 %shifted
  %value = freeze i8 %picked
  %result = select i1 %fits, i8 %value, i8 0
  ret i8 %result
}
IR
"$compiler" emit shift.ll -o plain.rs
"$compiler" emit shift.ll --opt -o optimized.rs
# The zext result is below 256. Require this comparison to disappear.
grep -Fq '256u64 & mask(16)' plain.rs
if grep -Fq '256u64 & mask(16)' optimized.rs; then
    echo "Unsigned range comparison was retained" >&2
    exit 1
fi
cat > proof.rs <<'RS'
#![forbid(unsafe_code)]
mod plain;
mod optimized;

#[kani::proof]
#[kani::unwind(12)]
fn speculative_shift() {
    let x: u8 = kani::any();
    let amount: u8 = kani::any();
    let protect: bool = kani::any();
    let fuel: u64 = kani::any();
    let args = [u64::from(x), u64::from(amount), u64::from(protect)];
    let result = x.checked_shl(u32::from(amount)).unwrap_or(if protect {113} else {0});
    let expected = (fuel >= 12).then_some(u64::from(result));
    assert_eq!(plain::entry_0(&args, fuel).ok(), expected);
    assert_eq!(optimized::entry_0(&args, fuel).ok(), expected);
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse proof.rs
