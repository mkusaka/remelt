#!/usr/bin/env bash
# Resolve arbitrary IDs and offsets against two real inline allocations.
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
cat > slots.ll <<'IR'
define i8 @slots(i8 %a, i8 %b) {
  %x = alloca i8
  %y = alloca i8
  store i8 %a, ptr %x
  store i8 %b, ptr %y
  %first = load i8, ptr %x
  ret i8 %first
}
IR
"$compiler" emit slots.ll -o slots.rs
grep -Fq 'const STACK_SLOTS: usize = 2;' slots.rs
cat >> slots.rs <<'RS'

#[kani::proof]
#[kani::unwind(4)]
fn inline_allocation_lifetime() {
    let mut m = Machine::new(0);
    let mark = m.mark();
    let first = m.alloc(1).unwrap();
    let second = m.alloc(1).unwrap();
    assert!(m.alloc(1).is_err());
    let a: u8 = kani::any();
    let b: u8 = kani::any();
    let word: u64 = kani::any();
    m.store(first, 8, u64::from(a)).unwrap();
    m.store(second, 8, u64::from(b)).unwrap();
    let read = m.load(word, 8);
    if word == first {
        assert_eq!(read, Ok(u64::from(a)));
    } else if word == second {
        assert_eq!(read, Ok(u64::from(b)));
    } else {
        assert!(read.is_err());
    }
    m.restore(mark);
    let fresh = m.alloc(1).unwrap();
    assert_eq!(fresh, 3u64 << 32);
    assert!(m.load(first, 8).is_err());
    assert!(m.load(second, 8).is_err());
    assert!(m.load(fresh, 8).is_err());
    m.store(fresh, 8, u64::from(a)).unwrap();
    assert_eq!(m.load(fresh, 8), Ok(u64::from(a)));
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse slots.rs
