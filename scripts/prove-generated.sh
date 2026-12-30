#!/usr/bin/env bash
# Verify generated entries, including the internal fast and dispatcher paths.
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

cat > edge.ll <<'IR'
define i64 @pick(i1 %cond, i64 %x, i64 %y) {
entry:
  br i1 %cond, label %left, label %join
left:
  br label %join
join:
  %out = phi i64 [ %x, %left ], [ %y, %entry ]
  ret i64 %out
}
; Retain the general dispatcher alongside the direct loop.
define ptr @memory() {
  %p = alloca i8
  ret ptr %p
}
IR
"$compiler" emit edge.ll -o dag.rs
cat >> dag.rs <<'RS'

#[kani::proof]
fn selected_edge_has_exact_cost() {
    let flag: bool = kani::any();
    let a: u64 = kani::any();
    let b: u64 = kani::any();
    let budget: u64 = kani::any();
    let mut fuel = budget;
    let result = dag0(&[u64::from(flag), a, b], &mut fuel);
    let cost = if flag { 4 } else { 3 };
    if budget < cost {
        assert!(result.is_err());
        // Each block charges its entire cost before execution.
        let before_join = cost - 2;
        assert_eq!(fuel, budget.saturating_sub(before_join));
    } else {
        assert_eq!(result, Ok(if flag { a } else { b }));
        assert_eq!(fuel, budget - cost);
    }
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse dag.rs

cat > swap.ll <<'IR'
define i64 @swap(i64 %x, i64 %y, i1 %which) {
entry:
  br label %loop
loop:
  %a = phi i64 [ %x, %entry ], [ %b, %loop ]
  %b = phi i64 [ %y, %entry ], [ %a, %loop ]
  %again = phi i1 [ true, %entry ], [ false, %loop ]
  br i1 %again, label %loop, label %exit
exit:
  %out = select i1 %which, i64 %a, i64 %b
  ret i64 %out
}
; Retain the general dispatcher alongside the direct loop.
define ptr @memory() {
  %p = alloca i8
  ret ptr %p
}
IR
"$compiler" emit swap.ll -o swap.rs
cat >> swap.rs <<'RS'

#[kani::proof]
#[kani::unwind(12)]
fn simultaneous_swap() {
    let flag: bool = kani::any();
    let a: u64 = kani::any();
    let b: u64 = kani::any();
    let result = execute("swap", &[a, b, u64::from(flag)], &mut Machine::new(11));
    assert_eq!(result, Ok(if flag { b } else { a }));
    let args = [a, b, u64::from(flag)];
    assert_eq!(entry_0(&args, 11), result);
    assert_eq!(entry_0(&args, 10), Err("out of fuel"));
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse swap.rs

cat > promoted.ll <<'IR'
define i8 @f(i8 %x) {
  %p = alloca i8
  store i8 %x, ptr %p
  %a = load i8, ptr %p
  %k = mul i8 99, 4
  %b = add i8 %a, %k
  store i8 %b, ptr %p
  %c = load i8, ptr %p
  ret i8 %c
}
IR
"$compiler" emit promoted.ll --opt -o promoted.rs
grep -Fq 'let mut r = [0u64;' promoted.rs
cat >> promoted.rs <<'RS'

#[kani::proof]
#[kani::unwind(12)]
fn promoted_byte_matches_specification() {
    let x: u64 = kani::any();
    let fuel: u64 = kani::any();
    let result = run("f", &[x], fuel);
    if fuel >= 8 {
        assert_eq!(result, Ok(u64::from((x as u8).wrapping_add(140))));
    } else {
        assert!(result.is_err());
    }
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse promoted.rs

cat > borrowed.ll <<'IR'
define i16 @peek(ptr %buf, ptr %p) {
  %val = load i16, ptr %p, align 1
  ret i16 %val
}
define ptr @after(ptr %p, ptr %result) {
  %val = load i16, ptr %p, align 1
  ret ptr %result
}
IR
"$compiler" emit borrowed.ll -o borrowed.rs
cat >> borrowed.rs <<'RS'

#[kani::proof]
#[kani::unwind(24)]
fn borrowed_word_checks_address_and_budget() {
    let bytes: [u8; 3] = kani::any();
    let ptr: u64 = kani::any();
    let fuel: u64 = kani::any();
    let result = direct_buffer("peek", &bytes, &[ptr], fuel).unwrap();
    // Slot one receives the base, regardless of the unused first argument.
    let positioned = direct_positioned::<1>("peek", &bytes, &[ptr], fuel).unwrap();
    if fuel < 8 {
        assert_eq!(positioned, Err("out of fuel"));
    } else {
        assert_eq!(positioned, Ok(u64::from(u16::from_le_bytes([bytes[0], bytes[1]]))));
    }
    // Position validation follows the input charge and precedes the load.
    let invalid = direct_positioned::<2>("peek", &bytes, &[ptr], fuel).unwrap();
    assert_eq!(invalid, Err(if fuel < 3 { "out of fuel" } else { "argument count" }));
    // A non-leading token must leave the address in slot zero unchanged.
    // The returned word is the base token on success, with identical traps.
    let positioned = direct_positioned::<1>("after", &bytes, &[ptr], fuel);
    assert_eq!(positioned, Some(result.map(|_| 1u64 << 32)));
    let args = [RegionArg::Offset(0), RegionArg::Scalar(ptr)];
    assert_eq!(direct_region::<false>("peek", &bytes, &args, fuel), Some(result));
    let ret: u64 = kani::any();
    let args = [RegionArg::Scalar(ptr), RegionArg::Scalar(ret)];
    let returned = direct_region::<true>("after", &bytes, &args, fuel).unwrap();
    // The first word supplies the load address. Check a returned pointer
    // after executing the load but before charging the three output bytes.
    if fuel < 5 {
        assert_eq!(returned, Err("out of fuel"));
    } else if ptr >> 32 != 1 {
        assert_eq!(returned, Err("invalid allocation"));
    } else if ptr as u32 > 1 {
        assert_eq!(returned, Err("out of bounds"));
    } else if ret != 0 && (ret >> 32 != 1 || ret as u32 > 3) {
        assert_eq!(returned, Err("region result"));
    } else if fuel < 8 {
        assert_eq!(returned, Err("out of fuel"));
    } else {
        assert_eq!(returned, Ok(if ret == 0 { u64::MAX } else { ret as u32 as u64 }));
    }
    assert_eq!(buffer_0(&bytes, &[ptr], fuel), result);
    let id = ptr >> 32;
    let off = ptr as u32;
    if fuel < 5 {
        assert_eq!(result, Err("out of fuel"));
    } else if id != 1 {
        assert_eq!(result, Err("invalid allocation"));
    } else if off > 1 {
        assert_eq!(result, Err("out of bounds"));
    } else if fuel < 8 {
        assert_eq!(result, Err("out of fuel"));
    } else {
        let i = off as usize;
        let expected = u64::from(bytes[i]) | (u64::from(bytes[i+1]) << 8);
        assert_eq!(result, Ok(expected));
    }
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse borrowed.rs

cat > division.ll <<'IR'
define i8 @unsigned_q(i8 %x, i8 %y) {
  %r = udiv i8 %x, %y
  ret i8 %r
}
define i8 @unsigned_r(i8 %x, i8 %y) {
  %r = urem i8 %x, %y
  ret i8 %r
}
define i8 @signed_q(i8 %x, i8 %y) {
  %r = sdiv i8 %x, %y
  ret i8 %r
}
define i8 @signed_r(i8 %x, i8 %y) {
  %r = srem i8 %x, %y
  ret i8 %r
}
IR
"$compiler" emit division.ll -o plain.rs
"$compiler" emit division.ll --opt -o optimized.rs
cat > division.rs <<'RS'
#![forbid(unsafe_code)]
mod plain;
mod optimized;

#[kani::proof]
#[kani::unwind(32)]
fn variable_byte_division_and_remainder() {
    let args: [u64; 2] = kani::any();
    let fuel: u64 = kani::any();
    let (a, b) = (args[0] as u8, args[1] as u8);
    let (x, y) = (a as i8, b as i8);
    // Both instructions are charged before division, even on a trap.
    let expected = |value: Option<u8>, trap: &'static str| {
        if fuel < 2 {
            Err("out of fuel")
        } else {
            value.map(u64::from).ok_or(trap)
        }
    };
    let uq = expected(a.checked_div(b), "division by zero");
    let ur = expected(a.checked_rem(b), "division by zero");
    let sq = expected(x.checked_div(y).map(|v| v as u8), "invalid signed division");
    let sr = expected(x.checked_rem(y).map(|v| v as u8), "invalid signed division");
    assert_eq!(plain::entry_0(&args, fuel), uq);
    assert_eq!(plain::entry_1(&args, fuel), ur);
    assert_eq!(plain::entry_2(&args, fuel), sq);
    assert_eq!(plain::entry_3(&args, fuel), sr);
    assert_eq!(optimized::entry_0(&args, fuel), uq);
    assert_eq!(optimized::entry_1(&args, fuel), ur);
    assert_eq!(optimized::entry_2(&args, fuel), sq);
    assert_eq!(optimized::entry_3(&args, fuel), sr);
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse division.rs

cat > signs.ll <<'IR'
declare float @llvm.fabs.f32(float)
declare double @llvm.fabs.f64(double)
declare float @llvm.copysign.f32(float, float)
declare double @llvm.copysign.f64(double, double)
define float @absolute32(float %x) {
  %r = call float @llvm.fabs.f32(float %x)
  ret float %r
}
define double @absolute64(double %x) {
  %r = call double @llvm.fabs.f64(double %x)
  ret double %r
}
define float @copy32(float %x, float %y) {
  %r = call float @llvm.copysign.f32(float %x, float %y)
  ret float %r
}
define double @copy64(double %x, double %y) {
  %r = call double @llvm.copysign.f64(double %x, double %y)
  ret double %r
}
IR
"$compiler" emit signs.ll -o signs_plain.rs
"$compiler" emit signs.ll --opt -o signs_opt.rs
cat > signs.rs <<'RS'
#![forbid(unsafe_code)]
mod signs_plain;
mod signs_opt;

#[kani::proof]
#[kani::unwind(16)]
fn floating_sign_payload_and_fuel() {
    let args: [u64; 2] = kani::any();
    let [x, y] = args;
    let fuel: u64 = kani::any();
    // Use integer remainders and signed comparisons to specify raw sign
    // replacement independently of the emitted bitwise operations.
    let magnitude32 = u64::from(x as u32 % (1u32 << 31));
    let magnitude64 = x % (1u64 << 63);
    let copied32 = magnitude32 + if (y as i32) < 0 { 1u64 << 31 } else { 0 };
    let copied64 = magnitude64 + if (y as i64) < 0 { 1u64 << 63 } else { 0 };
    let expected = |value: u64, cost: u64| {
        if fuel < cost { Err("out of fuel") } else { Ok(value) }
    };
    assert_eq!(signs_plain::entry_0(&[x], fuel), expected(magnitude32, 2));
    assert_eq!(signs_opt::entry_0(&[x], fuel), expected(magnitude32, 2));
    assert_eq!(signs_plain::entry_1(&[x], fuel), expected(magnitude64, 2));
    assert_eq!(signs_opt::entry_1(&[x], fuel), expected(magnitude64, 2));
    assert_eq!(signs_plain::entry_2(&args, fuel), expected(copied32, 4));
    assert_eq!(signs_opt::entry_2(&args, fuel), expected(copied32, 4));
    assert_eq!(signs_plain::entry_3(&args, fuel), expected(copied64, 4));
    assert_eq!(signs_opt::entry_3(&args, fuel), expected(copied64, 4));
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse signs.rs

# Compare full emissions including the call stack and fuel path.
cat > invoke.ll <<'IR'
declare i32 @__gcc_personality_v0(...)
define i64 @step(i64 %x, i64 %delta) {
  %r = add i64 %x, %delta
  ret i64 %r
}
define i64 @choose(i1 %flag, i64 %x) personality ptr @__gcc_personality_v0 {
entry:
  br i1 %flag, label %left, label %right
left:
  %a = invoke i64 @step(i64 %x, i64 1)
    to label %join unwind label %cleanup
right:
  %b = invoke i64 @step(i64 %x, i64 -1)
    to label %join unwind label %cleanup
join:
  %result = phi i64 [ %a, %left ], [ %b, %right ]
  ret i64 %result
cleanup:
  %ex = landingpad { ptr, i32 }
    cleanup
  resume { ptr, i32 } %ex
}
IR
cat > calls.ll <<'IR'
define i64 @step(i64 %x, i64 %delta) {
  %r = add i64 %x, %delta
  ret i64 %r
}
define i64 @choose(i1 %flag, i64 %x) {
entry:
  br i1 %flag, label %left, label %right
left:
  %a = call i64 @step(i64 %x, i64 1)
  br label %join
right:
  %b = call i64 @step(i64 %x, i64 -1)
  br label %join
join:
  %result = phi i64 [ %a, %left ], [ %b, %right ]
  ret i64 %result
}
IR
sed 's/i64 -1)/i64 -2)/' calls.ll > changed.ll
for mode in default optimized; do
    flags=()
    if [[ $mode == optimized ]]; then flags+=(--opt); fi
    for module in invoke calls changed; do
        "$compiler" emit "$module.ll" "${flags[@]}" -o "$module-$mode.rs"
    done
    cmp "invoke-$mode.rs" "calls-$mode.rs"
    if cmp -s "invoke-$mode.rs" "changed-$mode.rs"; then
        echo "Changed right edge was not detected" >&2
        exit 1
    fi
    echo "Normal-edge equivalence and negative control passed ($mode)"
done
