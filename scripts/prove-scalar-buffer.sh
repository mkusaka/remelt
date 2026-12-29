#!/usr/bin/env bash
# Include the real public scalar adapter, named dispatch and emitted body.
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
cat > scalar.ll <<'IR'
define i64 @probe(ptr %p, i8 %x) {
  %token = ptrtoint ptr %p to i64
  %q = udiv i8 42, %x
  %v = zext i8 %q to i64
  %r = or i64 %token, %v
  ret i64 %r
}
IR
"$compiler" emit scalar.ll -o scalar.rs
grep -Fq 'invoke::<2,POS>(entry_0,bytes.len(),args,fuel,5)' scalar.rs
cat >> scalar.rs <<'RS'

#[kani::proof]
#[kani::unwind(12)]
fn scalar_buffer_transfer_order() {
    let input: [u8;3] = kani::any();
    let mut bytes = input;
    let x: u64 = kani::any();
    let fuel: u64 = kani::any();
    let result = run_with_buffer("probe", &mut bytes, &[x], fuel)
        .map_err(|message| message == "out of fuel");
    let expected = if fuel < 8 {
        Err(true)
    } else if x as u8 == 0 {
        Err(false)
    } else if fuel < 11 {
        Err(true)
    } else {
        Ok((1u64 << 32) + u64::from(42 / (x as u8)))
    };
    assert_eq!(result, expected);
    assert_eq!(bytes, input);
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse scalar.rs
