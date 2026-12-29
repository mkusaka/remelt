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

cat > reduce.ll <<'IR'
define i8 @fold(i8 %x, i3 %end) {
entry:
  %seed = insertelement <2 x i8> <i8 poison, i8 7>, i8 %x, i32 0
  br label %loop
loop:
  %i = phi i3 [ 0, %entry ], [ %next, %loop ]
  %v = phi <2 x i8> [ %seed, %entry ], [ %sum, %loop ]
  %sum = add <2 x i8> %v, <i8 5, i8 -1>
  %next = add i3 %i, 2
  %done = icmp eq i3 %next, %end
  br i1 %done, label %exit, label %loop
exit:
  %r = call i8 @llvm.vector.reduce.xor.v2i8(<2 x i8> %sum)
  ret i8 %r
}
declare i8 @llvm.vector.reduce.xor.v2i8(<2 x i8>)
IR
"$compiler" emit reduce.ll -o reduce_plain.rs
"$compiler" emit reduce.ll --opt -o reduce_optimized.rs
for mode in reduce_plain reduce_optimized; do
    grep -q 'let backedges=' "$mode.rs"
    cat >> "$mode.rs" <<'RS'

#[kani::proof]
#[kani::unwind(12)]
fn strided_vector_phi_reduces_exactly() {
    let x: u8 = kani::any();
    let end: u8 = kani::any();
    let fuel: u64 = kani::any();
    let result = entry_0(&[u64::from(x),u64::from(end)], fuel);
    let bound = end & 7;
    let n = if bound == 0 { 4 } else { bound / 2 };
    if bound & 1 != 0 || fuel < 4 + 8*u64::from(n) {
        assert_eq!(result,Err("out of fuel"));
    } else {
        assert_eq!(result,Ok(u64::from(x.wrapping_add(5*n) ^ (7-n))));
    }
}
RS
    RUSTFLAGS=--edition=2024 "$verifier" --output-format terse "$mode.rs"
done

cat > extrema.ll <<'IR'
define i16 @extrema(i8 %x, i8 %y) {
  %lo = insertelement <2 x i8> poison, i8 %x, i32 0
  %v = insertelement <2 x i8> %lo, i8 %y, i32 1
  %signed = sext <2 x i8> %v to <2 x i16>
  %unsigned = zext <2 x i8> %v to <2 x i16>
  %low = call <2 x i16> @llvm.smax.v2i16(<2 x i16> %signed, <2 x i16> <i16 -4, i16 -4>)
  %high = call <2 x i16> @llvm.umin.v2i16(<2 x i16> %unsigned, <2 x i16> <i16 199, i16 199>)
  %small = trunc <2 x i16> %low to <2 x i8>
  %a = call i8 @llvm.vector.reduce.smin.v2i8(<2 x i8> %small)
  %b = call i16 @llvm.vector.reduce.umax.v2i16(<2 x i16> %high)
  %bits = zext i8 %a to i16
  %top = shl i16 %bits, 8
  %result = or i16 %top, %b
  ret i16 %result
}
declare <2 x i16> @llvm.smax.v2i16(<2 x i16>, <2 x i16>)
declare <2 x i16> @llvm.umin.v2i16(<2 x i16>, <2 x i16>)
declare i8 @llvm.vector.reduce.smin.v2i8(<2 x i8>)
declare i16 @llvm.vector.reduce.umax.v2i16(<2 x i16>)
IR
"$compiler" emit extrema.ll -o extrema_plain.rs
"$compiler" emit extrema.ll --opt -o extrema_optimized.rs
for mode in extrema_plain extrema_optimized; do
    cat >> "$mode.rs" <<'RS'

#[kani::proof]
#[kani::unwind(16)]
fn vector_casts_preserve_integer_extrema() {
    let x: u8 = kani::any();
    let y: u8 = kani::any();
    let expected = u16::from_le_bytes([
        x.max(y).min(199),
        (x as i8).min(y as i8).max(-4) as u8,
    ]);
    assert_eq!(entry_0(&[x.into(),y.into()],100),Ok(expected.into()));
}
RS
    RUSTFLAGS=--edition=2024 "$verifier" --output-format terse "$mode.rs"
done
