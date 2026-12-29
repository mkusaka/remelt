#!/usr/bin/env bash
# Check two packed output lanes against scalar arithmetic in both emission modes.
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

cat > lanes.ll <<'IR'
define i16 @lanes(i8 %a, i8 %b) {
  %first = insertelement <2 x i8> poison, i8 %a, i32 0
  %pair = insertelement <2 x i8> %first, i8 %b, i32 1
  %swap = shufflevector <2 x i8> %pair, <2 x i8> poison, <2 x i32> <i32 1, i32 0>
  %diff = call <2 x i8> @llvm.usub.sat.v2i8(<2 x i8> %pair, <2 x i8> %swap)
  %sum = add <2 x i8> %diff, <i8 1, i8 2>
  %low = extractelement <2 x i8> %sum, i32 0
  %high = extractelement <2 x i8> %sum, i32 1
  %l = zext i8 %low to i16
  %h = zext i8 %high to i16
  %top = shl i16 %h, 8
  %packed = or i16 %l, %top
  ret i16 %packed
}
declare <2 x i8> @llvm.usub.sat.v2i8(<2 x i8>, <2 x i8>)
IR
"$compiler" emit lanes.ll -o plain.rs
"$compiler" emit lanes.ll --opt -o optimized.rs
for mode in plain optimized; do
    echo "Checking $mode vector emission"
    cat >> "$mode.rs" <<'RS'

#[kani::proof]
#[kani::unwind(16)]
fn saturated_lanes_are_independent() {
    let a: u8 = kani::any();
    let b: u8 = kani::any();
    let expected = u16::from_le_bytes([
        a.saturating_sub(b).wrapping_add(1),
        b.saturating_sub(a).wrapping_add(2),
    ]);
    let got = entry_0(&[u64::from(a), u64::from(b)], 100);
    assert_eq!(got, Ok(u64::from(expected)));
}
RS
    RUSTFLAGS=--edition=2024 "$verifier" --output-format terse "$mode.rs"
done
