# Scalar floating-point semantics

The runtime carries bit patterns in `u64` registers. Binary32 occupies the low
32 bits and binary64 uses the entire register. Callers can pass
`u64::from(x.to_bits())` for an `f32` and `x.to_bits()` for an `f64`.
The return value uses the same representation. Virtual memory remains
little-endian.

Scalar `float` and `double` globals accept the same decimal and hexadecimal
literals as floating array elements. A `zeroinitializer` produces positive
zero. An explicit `-0.0` retains its sign. Binary32 initializers must narrow
exactly, including the payload of a hexadecimal NaN.

Ordinary `float` and `double` loads and stores transfer four or eight bytes
without floating-point arithmetic. An initialized value keeps its complete bit
pattern, including the sign of zero and the quiet or signaling bit of a
NaN. The same rule applies to a byte-aligned access with `align 1`.
The frontend checks the alignment operand for a supported power of two.
The guest must honor any promised alignment. The byte-level runtime does
not check the address against that promise.

## Operations

- `fadd`, `fsub`, `fmul`, `fdiv` and `frem` use the declared precision.
  The remainder uses a quotient truncated toward zero. Division by signed zero
  follows floating-point arithmetic, including infinities and NaNs.
- `llvm.fma` uses Rust's `mul_add` with one final rounding. For
  `llvm.fmuladd`, which permits contraction, Remelt chooses the fused result.
  A native target using separate multiply and add may differ. Ordinary
  `fmul` followed by `fadd` retains separate rounding. The cancellation test
  computes (1 + epsilon) times (1 - epsilon) minus one. The fused result is
  negative epsilon squared, while separate operations give zero.
- `fneg` flips exactly the sign bit. Same-width `bitcast` preserves every bit,
  including signed zeros and NaN payloads.
- `llvm.is.fpclass.f32` and `llvm.is.fpclass.f64` accept a constant `i32`
  mask from 0 to 1023 and return `i1`. From bit 0 through bit 9 the classes
  are signaling NaN, quiet NaN, negative infinity, negative normal,
  negative subnormal, negative zero, positive zero, positive subnormal,
  positive normal and positive infinity. The check uses the original
  bits so a signaling NaN stays distinguishable from a quiet NaN.
  [Native LLVM tests](../tests/fpclass.rs) cover individual and combined
  masks at category boundaries. The [Verus proof](../proofs/fpclass.py)
  checks the extracted runtime predicate against sign, exponent and
  fraction fields for every binary32 and binary64 encoding. It assumes
  the parser supplies the correct width, input bits and mask.
- All 16 `fcmp` predicates handle unordered comparisons explicitly. For example,
  ordered inequality is false when either operand is NaN. Unordered inequality
  is true in that case. Positive and negative zero compare equal.
- `fpext` and `fptrunc` convert between binary32 and binary64. Integer
  conversions to binary32 go directly to the destination precision, avoiding
  double rounding through an intermediate binary64.
- `fptosi` and `fptoui` truncate toward zero, then check the exact integer
  interval using power-of-two endpoints. For example, -0.75 converts to
  unsigned zero, while 256.0 cannot convert to an unsigned byte. NaNs,
  infinities and out-of-range conversions trap. LLVM models invalid results
  as poison, so an eager trap can reject programs where that value would
  remain unobserved.

## Scope and tests

The model assumes ordinary host floating-point execution with default rounding
and no flushing of subnormals. It does not model a dynamic floating-point
environment, exception flags, constrained intrinsics, fast-math assumptions,
scalable vectors or extended precision. NaN arithmetic and precision-changing casts
can change NaN sign or payload. Portable tests should compare NaN classes for
arithmetic. Bitwise checks also apply to memory transfers, same-width
`bitcast` and the payload preserved by `fneg`.

The runtime tests in `src/float_tests.rs` exercise both precisions, all comparison
predicates with both NaN positions, signed zeros, extreme integer bounds and
a 64-bit integer that would round differently through binary64. They exercise
the runtime directly. End-to-end translation also depends on the frontend's
supported syntax and target layout.

## Ordered arithmetic in emitted Rust

The emitter lowers binary32 and binary64 add, subtract, multiply, divide
and remainder to Rust operators on the corresponding float type. Each
operation decodes its own inputs and writes the result bits back to its
original register. Ordered vector sums and products keep their initial
value, lane order and instruction charges. The interpreter retains the
generic checked evaluator.

On Linux x86-64 with Ohm 1.100.0-18, a two-function module used an f32
sum of a runtime seed followed by 1, -16777216, 1 and 2, and an f64 product
of a runtime seed followed by -3, 0.5, 1.25 and -4. Both used the ordered
four-lane reduction intrinsics. After emission with `--opt`, the generated
source shrank from 15,787 to 7,952 bytes. A separate Rust crate called
the fixed entries with five units of fuel and converted the bits back to
floats. With `rustc -O` on both crates, the two caller bodies together
went from 94 assembly instructions including eight generic calls to 11
instructions with no calls. Clang 19.1.7 at `-O2 -ffp-contract=off` emitted
the same 11 instructions for the two scalar C expressions. Counts include
returns and exclude directives. These results concern generated code shape
for constant lanes and a variable seed. They do not measure throughput
or imply SIMD execution.

The cross-crate regression in `tests/zero_copy.rs` checks that the ordered
sum retains four float additions without dispatch. `tests/generated.rs`
exercises the runtime results and fuel boundaries.

## Negation and comparisons

For f32 and f64, emitted `fneg` toggles just the sign bit. The frontend
already lowers `fabs` and `copysign` to integer masks, so both keep that
path. All sixteen `fcmp` predicates use the original precision. Ordered
inequality excludes NaNs, whereas unordered equality accepts either NaN
input. The generated comparison test checks every ordered pair among nine
values at each precision, including both signed zeros, infinities, the
smallest positive subnormal and signaling and quiet NaNs. It compares
2,592 results and 18 negations with the interpreter.

A separate consumer used fixed entries with exact fuel for four functions:
f32 negation, f64 ordered less-than, f64 absolute value and f32 sign copy.
Under the same Linux x86-64 build settings as the reduction experiment,
the generated source went from 16,641 to 8,548 bytes. Together the
optimized consumer bodies went from 34 instructions and two calls to
11 instructions with no calls. The Clang reference also had 11 instructions.
The change removed calls to the generic unary and comparison helpers.
Absolute value and sign copy already compiled to bitwise operations.
