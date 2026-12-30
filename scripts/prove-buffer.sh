#!/usr/bin/env bash
# Compile the actual runtime and buffer adapter into a standalone Kani harness.
set -euo pipefail
cd "$(dirname "$0")/.."
verifier=$(command -v "${KANI:-kani}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp src/runtime.rs src/buffer.rs src/buffer_position.rs src/region.rs "$work"
cd "$work"
cat > proof.rs <<'RS'
#![forbid(unsafe_code)]
#![allow(dead_code)]
include!("runtime.rs");
include!("buffer.rs");
include!("buffer_position.rs");
include!("region.rs");

#[kani::proof]
fn region_pointer_and_scalar() {
    let offset: u64 = kani::any();
    let size: u64 = kani::any();
    let allocation: u32 = kani::any();
    let base = u64::from(allocation) << 32;
    let result = RegionArg::Offset(offset).resolve(base, size);
    if offset <= size && offset < 1u64 << 32 {
        let ptr = result.unwrap();
        assert_eq!(ptr >> 32, u64::from(allocation));
        assert_eq!(ptr as u32 as u64, offset);
    } else {
        assert!(result.is_err());
    }
    let value: u64 = kani::any();
    let output = region_result(value, base, size);
    if value == 0 {
        assert_eq!(output, Ok(u64::MAX));
    } else if value >> 32 == u64::from(allocation) && value - base <= size {
        let offset = output.unwrap();
        assert_eq!(offset, value - base);
        assert_eq!(RegionArg::Offset(offset).resolve(base, size), Ok(value));
    } else {
        assert!(output.is_err());
    }
    assert_eq!(RegionArg::Null.resolve(base, size), Ok(0));
    assert_eq!(RegionArg::Scalar(offset).resolve(base, size), Ok(offset));
}

#[kani::proof]
#[kani::unwind(8)]
fn inline_and_spilled_arguments() {
    let args: [u64; 3] = kani::any();
    let base: u64 = kani::any();
    let result: u64 = kani::any();
    let verify = |words: &mut [u64]| {
        assert_eq!(words.len(), 4);
        assert_eq!(words[0], base);
        for i in 0..3 {
            assert_eq!(words[i+1], args[i]);
        }
        Ok(result)
    };
    assert_eq!(buffer_arguments::<4>(base, &args, verify), Ok(result));
    assert_eq!(buffer_arguments::<3>(base, &args, verify), Ok(result));
}

#[kani::proof]
#[kani::unwind(8)]
fn positioned_guest_pointer() {
    let original: [u64; 5] = kani::any();
    let mut all = original;
    let index: usize = kani::any();
    let result = position_buffer(&mut all, index);
    assert_eq!(result.is_ok(), index < all.len());
    if result.is_err() {
        for i in 0..5 {
            assert_eq!(all[i], original[i]);
        }
    } else {
        assert_eq!(all[index], original[0]);
        for i in 0..4 {
            assert_eq!(all[if i < index { i } else { i + 1 }], original[i + 1]);
        }
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn two_byte_commit() {
    let original: [u8;2] = kani::any();
    let mut host = original;
    let replacement: [u8;2] = kani::any();
    let trap: bool = kani::any();
    let fuel: u64 = kani::any();
    let result = with_buffer(&mut host, &[], fuel, |m, args| {
        let p = args[0];
        let before = m.load(p,16)?;
        assert_eq!(before, u64::from(u16::from_le_bytes(original)));
        let word = u64::from(u16::from_le_bytes(replacement));
        m.store(p,16,word)?;
        assert_eq!(m.load(p,16)?, word);
        if trap {
            // Offset one leaves room for only one byte.
            m.store(p+1,16,0)?;
        }
        Ok(before)
    });
    if trap || fuel < 4 {
        assert!(result.is_err());
        assert_eq!(host, original);
    } else {
        assert_eq!(result.ok(), Some(u64::from(u16::from_le_bytes(original))));
        assert_eq!(host, replacement);
    }
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse proof.rs
