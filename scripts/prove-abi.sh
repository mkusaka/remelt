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
cat src/driver/abi_atomic.rs src/driver/abi_handle.rs src/driver/abi_buffer.rs > "$work/staging.rs"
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
define ptr @identity(ptr %p) {
  ret ptr %p
}
IR
"$compiler" emit scalar.ll --emit c-abi -o generated
cat >> generated/lib.rs <<'RS'

#[kani::proof]
#[kani::unwind(12)]
fn checked_span_alias_and_extent() {
    // The initial allocation is mutable, two bytes long and starts at offset 0.
    let first = RemeltWireSpan { token: 1u64 << 32, extent: 2 };
    let token: u64 = kani::any();
    let extent: u64 = kani::any();
    let second = RemeltWireSpan { token, extent };
    let extra: u8 = kani::any();
    let size = 2 + usize::from(extra);
    let ranges = remelt_span_layout(&[first, second], size);
    let null = token == 0 && extent == 0;
    let alias = (1u64 << 32..=(1u64 << 32) + 2).contains(&token) && extent == 2;
    let independent = (2u64 << 32..=(2u64 << 32) + u64::from(extra)).contains(&token)
        && (extent == u64::from(extra) || extent == (1u64 << 63) + u64::from(extra));
    assert_eq!(ranges.is_ok(), (extra == 0 && (null || alias)) || independent);
    if let Ok(groups) = ranges {
        assert_eq!(groups.len(), if independent { 2 } else { 1 });
        assert_eq!(groups[0].start, 0);
        assert_eq!(groups[0].end, 2);
        assert!(!groups[0].input_only);
        if independent {
            assert_eq!(groups[1].start, 2);
            assert_eq!(groups[1].end, size);
            assert_eq!(groups[1].input_only, extent >= 1u64 << 63);
        }
    }
}

#[kani::proof]
fn checked_span_pointer_result() {
    let value: u64 = kani::any();
    let first: u32 = kani::any();
    let second: u32 = kani::any();
    let a = first as usize;
    let b = second as usize;
    let groups = [
        RemeltSpanLayout { start: 0, end: a, input_only: true },
        RemeltSpanLayout { start: a, end: a + b, input_only: false },
    ];
    let translated = remelt_span_result(value, &groups);
    let allowed = value == 0
        || (1u64 << 32..=(1u64 << 32) + u64::from(first)).contains(&value)
        || (2u64 << 32..=(2u64 << 32) + u64::from(second)).contains(&value);
    assert_eq!(translated.ok(), allowed.then_some(value));
}

#[kani::proof]
fn abi_null_sentinel() {
    let offset: u64 = kani::any();
    let size: u64 = kani::any();
    let base = 1u64 << 32;
    let pointer = remelt_region_pointer(offset);
    let addr = pointer.resolve(base, size);
    if offset == u64::MAX {
        assert!(matches!(pointer, RegionArg::Null));
        assert!(matches!(addr, Ok(0)));
        assert!(matches!(region_result(0, base, size), Ok(u64::MAX)));
        assert!(RegionArg::Offset(offset).resolve(base, size).is_err());
    } else {
        assert!(matches!(pointer, RegionArg::Offset(n) if n == offset));
        if offset <= size && offset <= u32::MAX as u64 {
            assert!(matches!(addr, Ok(n) if n == base + offset));
            assert!(matches!(region_result(base + offset, base, size), Ok(n) if n == offset));
        } else {
            assert!(addr.is_err());
        }
    }
    assert!(matches!(RegionArg::Scalar(offset).resolve(base, size), Ok(n) if n == offset));
}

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

#[kani::proof]
#[kani::unwind(16)]
fn checked_abi_session() {
    let a: u8 = kani::any();
    let b: u8 = kani::any();
    let fuel: u64 = kani::any();
    let mut slot = remelt_sessions::SessionSlot::default();
    let id = slot.open().unwrap();
    assert_ne!(id, 0);
    assert_eq!(slot.open(), None);
    assert_eq!(slot.close(0), None);
    let args = [u64::from(a), u64::from(b)];
    let guest = slot.get(id).unwrap();
    let result = guest.run("quotient", &args, fuel);
    assert_eq!(result.is_ok(), fuel >= 2 && b != 0);
    let follow = guest.run("add", &args, 2);
    if result.is_ok() {
        assert_eq!(follow.unwrap(), u64::from(a.wrapping_add(b)));
    } else {
        assert!(follow.is_err());
    }
    assert_eq!(slot.close(id), Some(0));
    assert_eq!(slot.close(id), None);
    let next = slot.open().unwrap();
    assert_ne!(next, id);
    assert!(slot.get(id).is_none());
    assert_eq!(slot.get(next).unwrap().run("add", &args, 2).unwrap(), u64::from(a.wrapping_add(b)));
}
RS
RUSTFLAGS="--edition=2024 --cfg remelt_sessions" "$verifier" --output-format terse generated/lib.rs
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

#[kani::proof]
#[kani::unwind(12)]
fn checked_buffer_words() {
    let offset: u64 = kani::any();
    let count: u8 = kani::any();
    let value: u64 = kani::any();
    let bytes = StagedBytes::Inline { data: [0xa5; 16], len: 8 };
    let mut slot = BufferSlot(Some(Staging { id: 1, bytes }));
    let valid = offset < 8 && count > 0 && u64::from(count) <= 8 - offset;
    assert_eq!(slot.write_word(1, offset, count, value), valid.then_some(0));
    let observed = slot.read_word(1, offset, count);
    let mut expected = [0xa5; 8];
    if valid {
        let mut low = [0; 8];
        for i in 0..usize::from(count) {
            low[i] = (value >> (8 * i)) as u8;
            expected[offset as usize + i] = low[i];
        }
        assert_eq!(observed, Some(u64::from_le_bytes(low)));
    } else {
        assert_eq!(observed, None);
    }
    assert_eq!(slot.bytes(1).unwrap(), &expected);
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse staging.rs
