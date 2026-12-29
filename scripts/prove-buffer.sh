#!/usr/bin/env bash
# Compile the actual runtime and buffer adapter into a standalone Kani harness.
set -euo pipefail
cd "$(dirname "$0")/.."
verifier=$(command -v "${KANI:-kani}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp src/runtime.rs src/buffer.rs "$work"
cd "$work"
cat > proof.rs <<'RS'
#![forbid(unsafe_code)]
#![allow(dead_code)]
include!("runtime.rs");
include!("buffer.rs");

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
