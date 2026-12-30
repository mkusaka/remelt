#!/usr/bin/env bash
# Compile the actual runtime and session adapter into a standalone Kani harness.
set -euo pipefail
cd "$(dirname "$0")/.."
verifier=$(command -v "${KANI:-kani}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp src/runtime.rs src/session.rs "$work"
python3 -B proofs/stack.py --extract > "$work/stack.rs"
cd "$work"
cat > proof.rs <<'RS'
#![forbid(unsafe_code)]
#![allow(dead_code)]
include!("runtime.rs");
include!("session.rs");
include!("stack.rs");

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
#[kani::proof]
#[kani::unwind(4)]
fn stack_checkpoint_projection() {
    let id: u32 = kani::any();
    let depth: usize = kani::any();
    if id < GLOBAL_BASE && depth <= ALLOCATION_LIMIT {
        let tag = Machine::checkpoint(id, depth);
        assert_eq!(tag >> 48, 0x9000);
        assert_eq!((tag >> 17) & 0x7fff_ffff, u64::from(id));
        assert_eq!((tag & 0x1ffff) as usize, depth);
    }
    let token: u64 = kani::any();
    let floor: usize = kani::any();
    let first: u32 = kani::any();
    let second: u32 = kani::any();
    if first == 0 || first >= second || second >= GLOBAL_BASE { return; }
    let stack = [(first, 0), (second, 1)];
    let mut m = Projection {
        stack: &stack, storage: Count(2), globals: Count(0),
        next_id: second, fuel: 0, live: 0, issued: None, restored: None,
    };
    let encode = |id: u32, d: u64| 0x9000_0000_0000_0000 | (u64::from(id) << 17) | d;
    assert_eq!(m.stack_save(), encode(second, 2));
    let expected = if floor == 0 && token == encode(0, 0) {
        Some(0)
    } else if floor <= 1 && token == encode(first, 1) {
        Some(1)
    } else if floor <= 2 && token == encode(second, 2) {
        Some(2)
    } else { None };
    assert_eq!(m.stack_restore(token, floor).is_ok(), expected.is_some());
    assert_eq!(m.restored, expected);
}

#[kani::proof]
fn stack_array_admission() {
    let count: u64 = kani::any();
    let live: usize = kani::any();
    let objects: usize = kani::any();
    let last: u32 = kani::any();
    let fuel: u64 = kani::any();
    if live > MEMORY_LIMIT || objects > ALLOCATION_LIMIT || last >= GLOBAL_BASE {
        return;
    }
    let mut m = Projection {
        stack: &[], storage: Count(objects), globals: Count(0),
        next_id: last, live, fuel, issued: None, restored: None,
    };
    let ok = objects < 65536 && last < 0x7fff_ffff
        && count <= ((16777216 - live) / 8) as u64 && count <= fuel / 8;
    assert_eq!(m.stack_array(8, count).is_ok(), ok);
    let size = if ok { Some(count * 8) } else { None };
    assert_eq!(m.issued, size);
    assert_eq!(m.fuel, fuel - size.unwrap_or(0));
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse proof.rs
