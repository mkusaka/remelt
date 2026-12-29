#!/usr/bin/env bash
# Check emitted Rust boundary conversions, including normal and trap statuses.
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
cat src/driver/abi_atomic.rs src/driver/abi_buffer.rs > "$work/staging.rs"
cd "$work"
cat > scalar.ll <<'IR'
define i8 @add(i8 %a, i8 %b) {
  %sum = add i8 %a, %b
  ret i8 %sum
}
define float @neg(float %x) {
  %result = fneg float %x
  ret float %result
}
define i8 @quotient(i8 %a, i8 %b) {
  %result = udiv i8 %a, %b
  ret i8 %result
}
IR
"$compiler" emit scalar.ll --emit c-abi -o generated
cat >> generated/lib.rs <<'RS'

#[kani::proof]
#[kani::unwind(16)]
fn checked_scalar_abi() {
    let a: u8 = kani::any();
    let b: u8 = kani::any();
    let payload: u32 = kani::any();
    let fuel: u64 = kani::any();
    let sum = remelt_bridge_0_export(fuel, a, b);
    let neg = remelt_bridge_1_export(fuel, f32::from_bits(payload));
    let div = remelt_bridge_2_export(fuel, a, b);
    if fuel < 2 {
        assert_eq!((sum.status, sum.value), (1, 0));
        assert_eq!((neg.status, neg.value.to_bits()), (1, 0));
        assert_eq!((div.status, div.value), (1, 0));
    } else {
        assert_eq!((sum.status, sum.value), (0, a.wrapping_add(b)));
        assert_eq!((neg.status, neg.value.to_bits()), (0, payload ^ (1 << 31)));
        match a.checked_div(b) {
            Some(n) => assert_eq!((div.status, div.value), (0, n)),
            None => assert_eq!((div.status, div.value), (2, 0)),
        }
    }
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse generated/lib.rs
# Exercise the exact slot implementation, excluding platform TLS registration.
cat >> staging.rs <<'RS'

#[kani::proof]
#[kani::unwind(8)]
fn checked_buffer_staging() {
    let offset: u64 = kani::any();
    let byte: u8 = kani::any();
    let mut slot = BufferSlot(None);
    let id = slot.allocate(2).unwrap();
    assert_ne!(id, 0);
    assert_eq!(slot.allocate(1), None);
    assert_eq!(slot.write(id, offset, byte), (offset < 2).then_some(0));
    assert_eq!(slot.read(id, offset), (offset < 2).then_some(i32::from(byte)));
    for i in 0..2 {
        assert_eq!(slot.read(id, i), Some(if i == offset { i32::from(byte) } else { 0 }));
    }
    assert_eq!(slot.free(id), Some(0));
    assert_eq!(slot.free(id), None);
    assert_eq!(slot.read(id, offset), None);
    let next = slot.allocate(0).unwrap();
    assert_ne!(id, next);
    assert_eq!(slot.write(id, offset, byte), None);
    assert_eq!(slot.free(id), None);
    assert_eq!(slot.free(next), Some(0));
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse staging.rs
