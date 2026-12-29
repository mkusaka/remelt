#!/usr/bin/env bash
# Compile the actual runtime and session adapter into a standalone Kani harness.
set -euo pipefail
cd "$(dirname "$0")/.."
verifier=$(command -v "${KANI:-kani}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp src/runtime.rs src/session.rs "$work"
cd "$work"
cat > proof.rs <<'RS'
#![forbid(unsafe_code)]
#![allow(dead_code)]
include!("runtime.rs");
include!("session.rs");

#[kani::proof]
#[kani::unwind(4)]
fn persistent_call_boundary() {
    let mut instance = Session::new();
    let first: u64 = kani::any();
    let next: u64 = kani::any();
    let cost: u64 = kani::any();
    let value: u64 = kani::any();
    let r = instance.call(first, |m| {
        assert!(m.first_entry());
        m.charge(cost)?;
        Ok(value)
    });
    assert_eq!(r.is_ok(), first >= cost);
    if let Ok(x) = r { assert_eq!(x, value); }
    let mut entered = false;
    let second = instance.call(next, |m| {
        entered = true;
        assert!(first >= cost);
        assert!(!m.first_entry());
        m.charge(next)?;
        assert_eq!(m.fuel, 0);
        Err("trap")
    });
    assert!(second.is_err());
    assert_eq!(entered, first >= cost);
    assert!(instance.call(first, |_| unreachable!()).is_err());
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse proof.rs
