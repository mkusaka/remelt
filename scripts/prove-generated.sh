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
fn borrowed_word_positioned_base() {
    let bytes: [u8; 3] = kani::any();
    let ptr: u64 = kani::any();
    let fuel: u64 = kani::any();
    // Slot one receives the base, regardless of the unused first argument.
    let positioned = direct_positioned::<1>("peek", &bytes, &[ptr], fuel).unwrap();
    if fuel < 8 {
        assert_eq!(positioned, Err("out of fuel"));
    } else {
        assert_eq!(positioned, Ok(u64::from(u16::from_le_bytes([bytes[0], bytes[1]]))));
    }
}

#[kani::proof]
#[kani::unwind(24)]
fn borrowed_word_invalid_position() {
    let bytes: [u8; 3] = kani::any();
    let ptr: u64 = kani::any();
    let fuel: u64 = kani::any();
    // Position validation follows the input charge and precedes the load.
    let invalid = direct_positioned::<2>("peek", &bytes, &[ptr], fuel).unwrap();
    assert_eq!(invalid, Err(if fuel < 3 { "out of fuel" } else { "argument count" }));
}

#[kani::proof]
#[kani::unwind(24)]
fn borrowed_word_positioned_result() {
    let bytes: [u8; 3] = kani::any();
    let ptr: u64 = kani::any();
    let fuel: u64 = kani::any();
    let result = direct_buffer("peek", &bytes, &[ptr], fuel).unwrap();
    // A non-leading token must leave the address in slot zero unchanged.
    // The returned word is the base token on success, with identical traps.
    let positioned = direct_positioned::<1>("after", &bytes, &[ptr], fuel);
    assert_eq!(positioned, Some(result.map(|_| 1u64 << 32)));
}

#[kani::proof]
#[kani::unwind(24)]
fn borrowed_word_region_scalar() {
    let bytes: [u8; 3] = kani::any();
    let ptr: u64 = kani::any();
    let fuel: u64 = kani::any();
    let result = direct_buffer("peek", &bytes, &[ptr], fuel).unwrap();
    let args = [RegionArg::Offset(0), RegionArg::Scalar(ptr)];
    assert_eq!(direct_region::<false>("peek", &bytes, &args, fuel), Some(result));
}

#[kani::proof]
#[kani::unwind(24)]
fn borrowed_word_region_result() {
    let bytes: [u8; 3] = kani::any();
    let ptr: u64 = kani::any();
    let fuel: u64 = kani::any();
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
}

#[kani::proof]
#[kani::unwind(24)]
fn borrowed_word_public_buffer() {
    let bytes: [u8; 3] = kani::any();
    let ptr: u64 = kani::any();
    let fuel: u64 = kani::any();
    let result = direct_buffer("peek", &bytes, &[ptr], fuel).unwrap();
    assert_eq!(buffer_0(&bytes, &[ptr], fuel), result);
}

#[kani::proof]
#[kani::unwind(24)]
fn borrowed_word_checks_address_and_budget() {
    let bytes: [u8; 3] = kani::any();
    let ptr: u64 = kani::any();
    let fuel: u64 = kani::any();
    let result = direct_buffer("peek", &bytes, &[ptr], fuel).unwrap();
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

// Both instructions are charged before division, even on a trap.
// Each exported entry has the same full input domain and unwind bound.
fn expected(fuel: u64, value: Option<u8>, trap: &'static str) -> Result<u64, &'static str> {
    if fuel < 2 {
        Err("out of fuel")
    } else {
        value.map(u64::from).ok_or(trap)
    }
}

#[kani::proof]
#[kani::unwind(32)]
fn variable_byte_udiv_plain() {
    let args: [u64; 2] = kani::any();
    let fuel: u64 = kani::any();
    let (a, b) = (args[0] as u8, args[1] as u8);
    let value = a.checked_div(b);
    assert_eq!(plain::entry_0(&args, fuel), expected(fuel, value, "division by zero"));
}

#[kani::proof]
#[kani::unwind(32)]
fn variable_byte_urem_plain() {
    let args: [u64; 2] = kani::any();
    let fuel: u64 = kani::any();
    let (a, b) = (args[0] as u8, args[1] as u8);
    let value = a.checked_rem(b);
    assert_eq!(plain::entry_1(&args, fuel), expected(fuel, value, "division by zero"));
}

#[kani::proof]
#[kani::unwind(32)]
fn variable_byte_sdiv_plain() {
    let args: [u64; 2] = kani::any();
    let fuel: u64 = kani::any();
    let (a, b) = (args[0] as i8, args[1] as i8);
    let value = a.checked_div(b).map(|v| v as u8);
    assert_eq!(plain::entry_2(&args, fuel), expected(fuel, value, "invalid signed division"));
}

#[kani::proof]
#[kani::unwind(32)]
fn variable_byte_srem_plain() {
    let args: [u64; 2] = kani::any();
    let fuel: u64 = kani::any();
    let (a, b) = (args[0] as i8, args[1] as i8);
    let value = a.checked_rem(b).map(|v| v as u8);
    assert_eq!(plain::entry_3(&args, fuel), expected(fuel, value, "invalid signed division"));
}

#[kani::proof]
#[kani::unwind(32)]
fn variable_byte_udiv_optimized() {
    let args: [u64; 2] = kani::any();
    let fuel: u64 = kani::any();
    let (a, b) = (args[0] as u8, args[1] as u8);
    let value = a.checked_div(b);
    assert_eq!(optimized::entry_0(&args, fuel), expected(fuel, value, "division by zero"));
}

#[kani::proof]
#[kani::unwind(32)]
fn variable_byte_urem_optimized() {
    let args: [u64; 2] = kani::any();
    let fuel: u64 = kani::any();
    let (a, b) = (args[0] as u8, args[1] as u8);
    let value = a.checked_rem(b);
    assert_eq!(optimized::entry_1(&args, fuel), expected(fuel, value, "division by zero"));
}

#[kani::proof]
#[kani::unwind(32)]
fn variable_byte_sdiv_optimized() {
    let args: [u64; 2] = kani::any();
    let fuel: u64 = kani::any();
    let (a, b) = (args[0] as i8, args[1] as i8);
    let value = a.checked_div(b).map(|v| v as u8);
    assert_eq!(optimized::entry_2(&args, fuel), expected(fuel, value, "invalid signed division"));
}

#[kani::proof]
#[kani::unwind(32)]
fn variable_byte_srem_optimized() {
    let args: [u64; 2] = kani::any();
    let fuel: u64 = kani::any();
    let (a, b) = (args[0] as i8, args[1] as i8);
    let value = a.checked_rem(b).map(|v| v as u8);
    assert_eq!(optimized::entry_3(&args, fuel), expected(fuel, value, "invalid signed division"));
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

# Exercise the guest throw, local cleanup and cross-frame catch on one path.
cat > transfer.ll <<'IR'
@_ZTIi = external constant ptr
declare i32 @__gxx_personality_v0(...)
declare void @__cxa_throw(ptr, ptr, ptr)
declare ptr @__cxa_allocate_exception(i64)
declare ptr @__cxa_begin_catch(ptr)
declare void @__cxa_end_catch()
define i64 @step(i1 %flag, i32 %value) personality ptr @__gxx_personality_v0 {
entry:
  br i1 %flag, label %fail, label %ok
fail:
  %obj = call ptr @__cxa_allocate_exception(i64 4)
  store i32 %value, ptr %obj
  invoke void @__cxa_throw(ptr %obj, ptr @_ZTIi, ptr null) to label %dead unwind label %clean
dead:
  unreachable
clean:
  %pad = landingpad { ptr, i32 } cleanup
  resume { ptr, i32 } %pad
ok:
  ret i64 42
}
define i64 @outer(i1 %flag, i32 %value) personality ptr @__gxx_personality_v0 {
entry:
  %result = invoke i64 @step(i1 %flag, i32 %value) to label %normal unwind label %caught
normal:
  ret i64 %result
caught:
  %pad = landingpad { ptr, i32 } catch ptr null
  %obj = extractvalue { ptr, i32 } %pad, 0
  %ptr = call ptr @__cxa_begin_catch(ptr %obj)
  %i = load i32, ptr %ptr
  %v = zext i32 %i to i64
  call void @__cxa_end_catch()
  ret i64 %v
}
IR
"$compiler" emit transfer.ll -o transfer.rs
cat > contract.rs <<'RS'
// Keep the exact error bytes while bounding each comparison loop.
// The longest diagnostic has three six-byte chunks.
fn check_error(result: Trap<u64>, expected: &str) {
    let actual = result.unwrap_err().as_bytes();
    assert_eq!(actual.len(), expected.len());
    let expected = expected.as_bytes();
    assert_eq!(&actual[..6], &expected[..6]);
    if actual.len() > 12 {
        assert_eq!(&actual[6..12], &expected[6..12]);
        assert_eq!(&actual[12..], &expected[12..]);
    } else {
        assert_eq!(&actual[6..], &expected[6..]);
    }
}

fn check_transfer(outer: bool, flag: bool, word: u64, budget: u64) {
    let entry = if outer { "outer" } else { "step" };
    let mut m = Machine::new(budget);
    let result = execute(entry, &[u64::from(flag), word], &mut m);
    let cost = match (outer, flag) {
        (false, false) => 2,
        (true, false) => 4,
        (false, true) => 11,
        (true, true) => 19,
    };
    if budget < cost {
        check_error(result, "out of fuel");
        return;
    }
    assert_eq!(m.fuel, budget - cost);
    if flag && !outer {
        check_error(result, "uncaught exception");
        assert_eq!(m.exception, Some(1 << 32));
        assert_eq!(m.live, 4);
    } else {
        assert_eq!(result, Ok(if flag { word & 0xffff_ffff } else { 42 }));
        assert_eq!(m.exception, None);
        assert_eq!(m.live, 0);
    }
}
RS
# Replay the contract on the complete generated runtime, including storage.
cat transfer.rs contract.rs > replay.rs
cat >> replay.rs <<'RS'
fn main() {
    for outer in [false, true] {
        for flag in [false, true] {
            for word in [0, 1, 1 << 31, 1 << 32, u64::MAX] {
                for budget in (0..=20).chain([u64::MAX]) {
                    check_transfer(outer, flag, word, budget);
                }
            }
        }
    }
}
RS
rustc --edition=2024 -Funsafe-code -C link-arg=-fuse-ld=mold replay.rs -o replay
./replay
# The fixture needs one caller, no PHIs or stack objects, and one heap word.
# Keep the generated dispatch arms and fuel subtraction intact.
python3 - <<'PY'
from pathlib import Path

source = Path("transfer.rs").read_text()
def section(start, end):
    if source.count(start) != 1:
        raise SystemExit(f"Review transfer projection at {start}")
    body = source[source.index(start):]
    return body[:body.index(end)]

frame = section("struct Frame {", "#[inline]")
dispatch = section("fn execute(", "\n        }\n    }\n}\n") + "\n        }\n    }\n}\n"
for old, new in [
    ("regs: Vec<u64>", "regs: [u64; 10]"),
    ("regs: vec![0; count]", "regs: { assert!(count <= 10); [0; 10] }"),
]:
    if frame.count(old) != 1:
        raise SystemExit(f"Review frame projection at {old}")
    frame = frame.replace(old, new)
for old, new in [
    ("if m.first_entry() { install(m)?; }", ""),
    ("Vec::<Frame>::new()", "Callers(None)"),
    ("let mut phis = Vec::<(usize,u64)>::new();", ""),
]:
    if dispatch.count(old) != 1:
        raise SystemExit(f"Review dispatcher projection at {old}")
    dispatch = dispatch.replace(old, new)
charge = section("pub(crate) fn charge(", "    fn check_allocation(")
mask = section("pub(crate) fn mask(", "#[inline]")
tags = section("pub(crate) fn tag_exception(", "    fn heap_index(")
adjust = section("pub(crate) fn catch_value(", "    // The caller removes")
Path("unwind.rs").write_text("""
#![forbid(unsafe_code)]
type Trap<T> = Result<T, &'static str>;
struct Callers(Option<Frame>);
impl Callers {
    fn len(&self) -> usize { usize::from(self.0.is_some()) }
    fn push(&mut self, fr: Frame) { assert!(self.0.replace(fr).is_none()); }
    fn pop(&mut self) -> Option<Frame> { self.0.take() }
}
// Keep the production tag/selector code. Its sole payload is one
// four-byte allocation, and the word value is modeled separately.
struct Allocation { exception_tag: u8, bytes: [u8; 4] }
struct Machine {
    storage: [Allocation; 1],
    fuel: u64, live: usize, value: Option<u64>, exception: Option<u64>,
}
impl Machine {
    fn new(fuel: u64) -> Self {
        Self { storage: [Allocation { exception_tag: 0, bytes: [0; 4] }],
               fuel, live: 0, value: None, exception: None }
    }
    fn heap_index(&self, ptr: u64) -> Trap<usize> {
        assert!(ptr == 1 << 32 && self.live == 4);
        Ok(0)
    }
    fn mark(&self) -> usize { 0 }
    fn restore(&mut self, mark: usize) { assert_eq!(mark, 0); }
    fn heap_alloc(&mut self, size: u64, zero: bool) -> Trap<u64> {
        assert!(size == 4 && !zero && self.live == 0);
        self.charge(size)?;
        self.live = 4;
        Ok(1 << 32)
    }
    fn store(&mut self, p: u64, w: u32, v: u64) -> Trap<()> {
        assert!(p == 1 << 32 && w == 32 && self.live == 4);
        self.value = Some(v & 0xffff_ffff);
        Ok(())
    }
    fn load(&self, p: u64, w: u32) -> Trap<u64> {
        assert!(p == 1 << 32 && w == 32 && self.live == 4);
        Ok(self.value.unwrap())
    }
    fn heap_free(&mut self, p: u64) -> Trap<()> {
        assert!(p == 1 << 32 && self.live == 4);
        assert_eq!(self.storage[0].exception_tag, 1);
        self.storage[0].exception_tag = 0;
        self.live = 0;
        self.value = None;
        Ok(())
    }
""" + charge + tags + """
}
// A separate live eight-byte slot for the handler adjustment. The
// object ID and stored guest pointer are independent of each other.
struct Slot { exception_tag: u8 }
struct CatchObject { storage: [Slot; 1], word: u64 }
impl CatchObject {
    fn heap_index(&self, ptr: u64) -> Trap<usize> {
        assert!(ptr == 1 << 32);
        Ok(0)
    }
    fn load(&mut self, ptr: u64, width: u32) -> Trap<u64> {
        assert!(ptr == 1 << 32 && width == 64);
        Ok(self.word)
    }
""" + adjust + """
}
fn cast(op: &str, width: u32, value: u64, out: u32) -> Trap<u64> {
    assert!(op == "bitcast" && width == 64 && out == 64);
    Ok(value)
}
fn gep(p: u64, stride: usize, width: u32, index: u64) -> Trap<u64> {
    assert!(stride == 1 && width == 64 && index == 0);
    Ok(p)
}
""" + mask + frame + dispatch + Path("contract.rs").read_text())
PY
cat >> unwind.rs <<'RS'

#[kani::proof]
#[kani::unwind(8)]
fn guest_exception_transfer() {
    let word: u64 = kani::any();
    let budget: u64 = kani::any();
    check_transfer(false, false, word, budget);
    check_transfer(false, true, word, budget);
    check_transfer(true, false, word, budget);
    check_transfer(true, true, word, budget);
}

#[kani::proof]
#[kani::unwind(2)]
fn guest_exception_selector() {
    // A valid live four-byte slot, arbitrary tag and declared payload
    // size. Test both first tagging and attempts to overwrite a tag.
    let mut m = Machine::new(0);
    let ptr = 1 << 32;
    m.live = 4;
    let tag: u8 = kani::any();
    let word: u64 = kani::any();
    let mut object = CatchObject { storage: [Slot { exception_tag: tag }], word };
    let adjusted = object.catch_value(ptr);
    if tag == 0 || tag > 15 {
        assert!(adjusted.is_err());
    } else {
        assert_eq!(adjusted, Ok(if tag == 15 { word } else { ptr }));
    }
    let bytes: u8 = kani::any();
    let old: u8 = kani::any();
    m.storage[0].exception_tag = old;
    let result = m.tag_exception(ptr, tag, bytes);
    let valid = tag != 0 && tag <= 15 && old == 0 && bytes == 4;
    assert!(result.is_ok() == valid);
    assert!(m.storage[0].exception_tag == if valid { tag } else { old });
    assert!(m.exception.is_none());
    if !valid {
        return;
    }

    // Compare the generated selector with a lookup table instead of
    // shifting a bit by the tag. Include all three frontend fallbacks.
    let mask: u16 = kani::any();
    let fallback = if kani::any() { None } else if kani::any() { Some(0) } else { Some(16) };
    assert!(m.enter_pad(mask, fallback).is_err());
    m.exception = Some(ptr);
    let bits: [u16; 15] = [
        2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384, 32768,
    ];
    let matches = mask & bits[usize::from(tag) - 1] != 0;
    let expected = if matches { Some(tag) } else { fallback };
    let selected = m.enter_pad(mask, fallback).unwrap();
    assert_eq!(selected, expected.map(|s| (ptr, u64::from(s))));
    assert_eq!(m.exception, if expected.is_some() { None } else { Some(ptr) });
    assert!(m.storage[0].exception_tag == tag && m.live == 4);

    m.storage[0].exception_tag = 0;
    m.exception = Some(ptr);
    assert!(m.enter_pad(mask, fallback).is_err());
    assert_eq!(m.exception, Some(ptr));
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse unwind.rs
