# Verification contract

Start with the [machine-readable inventory](proofs.json). The properties
have different quantifiers. A proof of a model relies on its preconditions.
A bounded proof checks the actual Rust program within its harness and unwind
bounds. A translation check compares particular emissions. None of the
counts below measures the percentage of the compiler proved correct.

## How to reproduce

Run from the repository root with mold, llvm-as, Python 3, the selected
Rust frontend, Kani 0.69.0 and Verus 0.2026.12.27.fb52791. The pinned
Verus archive supplies Z3 4.16.0. Use Ohm locally and official Cargo in
[CI](../.github/workflows/verification.yml). Set VERUS, KANI and Z3 to
the matching executables if they are outside PATH.

```bash
python3 -B scripts/test-proof-results.py
python3 scripts/check-proofs.py
bash scripts/prove-models.sh
bash scripts/prove-symbolic.sh
bash scripts/prove-arithmetic.sh
bash scripts/prove-generated.sh
bash scripts/prove-shift.sh
bash scripts/prove-promotion.sh
bash scripts/prove-vector.sh
bash scripts/prove-buffer.sh
bash scripts/prove-abi.sh
bash scripts/prove-instance.sh
bash scripts/prove-byte.sh
bash scripts/prove-c-pair.sh
bash scripts/prove-fields.sh
bash scripts/prove-scalar-buffer.sh
bash scripts/prove-c-buffer.sh
bash scripts/prove-commit.sh
bash scripts/prove-interpreter.sh
```

The inventory checks SHA-256 review anchors for Rust sources, proof code
and replay scripts, as well as Kani harness names and unwind bounds. When
a source changes, review the mapping between it and the obligations, rerun
the affected checks, then update the corresponding digest and scope.
A matching digest alone proves no property.

The [result checker](../scripts/check-proof-results.py) also compares
the per-unit Verus counts and the names and totals from Kani logs to
the inventory. This revision expects 319 obligations in 35 units and
57 Kani harnesses in 63 executions. Three lane proofs run in both
emission modes and the [parity proof](compat-compiler-rt.md) runs four times. CI requires successful exits and matching logs.
The parser depends on the pinned tool versions. Review changes to
summary formats before accepting new evidence.

Solver errors, missing answers,
timeouts and unknown results fail the symbolic checks. Negative controls
require counterexamples to incorrect arithmetic, a wrong ordered predicate
and an inclusive upper bound. They also reject unexpected Rust templates,
fast-math flags and wrong return registers.

## Actual Rust and generated code

[Recursive calls](proof-calls.md) use a path-specific Verus proof at all
starting depths, a Kani projection at depth 62 and 8,384 concrete tests
of the original evaluator. The whole-crate Kani attempt remains inconclusive.

[Kani runtime checks](proof-runtime.md) cover masks, signed values, widths,
integer comparisons, shifts, division guards, byte division, modular
arithmetic, saturation, bitcasts, sign changes, unary operations, pointer
tokens, GEP offsets and fuel. The runtime suite is compiled in this crate
with `cargo kani --lib` on CI and can be run on the same sources with the
standalone replay script. [Generated checks](ci.md) cover branches, PHI
swaps, private slots, [shifts](shift-proof.md), [two-slot promotion](promotion-proof.md)
and a two-lane saturating subtraction. The [buffer commit check](../scripts/prove-commit.sh) extracts the actual
post-access code and tests four symbolic output bytes with all initialization
patterns, all budgets and return values. [Runtime checks](../proofs/runtime.py)
extract the fuel and allocation ID methods and use them in the non-null,
positive-size resize path. Starting after heap lookup and size conversion,
the proof checks the acceptance threshold, exact fuel and live byte
accounting, fresh ID installation, and unchanged state on failure. It
models the heap index by the unique key of the resolved slot. The extractor
checks the sequence of removal, resize and insertion before projecting
those operations. This assumes a consistent starting index and successful
host allocation. It does not verify the map implementation, the byte
contents, or the null and zero-size branches.
[Allocation admission](../proofs/limits.py) extracts the production guard
and both limits. It uses vectors of unit values because the guard reads
only their lengths. Given valid starting totals, Verus proves for every
request size that the guard succeeds exactly when the new totals fit
16 MiB and 65,536 objects. It also proves that the addition fits in
`usize` on success. The proof does not establish that the allocator can
provide memory. [Call guards](../proofs/dispatch.py) link the token
and depth rules to the production expressions.

### Integer templates

[The scalar checker](../proofs/scalar.py) enumerates widths i1 through i64.

| Group | Templates |
| --- | ---: |
| Modular add, subtract, multiply and bitwise AND, OR, XOR | 384 |
| Signed and unsigned min/max intrinsics | 256 |
| Unsigned saturating addition and subtraction | 128 |
| All integer comparison predicates | 640 |
| Scalar integer select | 64 |
| All legal width pairs for trunc, zext and sext | 6,048 |
| Every valid constant count for shl, lshr and ashr | 6,240 |

Each of the 13,760 functions is accepted by llvm-as. In both default and
optimized emission the checker matches its complete entry text, including
argument masks, register count, two-unit fuel threshold, result mask and
dispatch route. It requires 27,520 matches. For each template a handwritten
SMT translation models the Rust 64-bit operations, masking and signed
shifts. A separate native-width bit-vector expression models the
corresponding LLVM operation. Both use the same opcode and width enumeration. The disjunction of differences in each of
171 groups must be unsatisfiable for arbitrary incoming u64 words. The
guard rejects both insufficient budgets before execution. This checks
the named entry shapes with the documented semantics of Rust helpers.
It does not quantify over arbitrary Rust syntax, arbitrary operand graphs,
noncanonical LLVM text, arithmetic flags or multi-operation composition.
This enumeration covers 14 primary opcode names and calls to the four
integer min/max intrinsics and two unsigned saturation intrinsics. The
saturation checks match each direct expression including input masks
and the addition clamp. They separately check the interpreter helper. They compare native-width carry and
borrow with a 65-bit addition clamped to u64 then to the declared width,
and with subtraction bounded below by zero. These checks rely on the
standard Rust saturation methods. The enumeration
excludes variable shifts, division,
remainder, pointer casts, vectors, aggregates and arbitrary calls.
Some have narrower runtime or model checks below.

### Missing lanes in vector PHIs

[The PHI checker](../proofs/vector_phi.py) checks the decoder's treatment
of missing literal and register lanes and the construction of scalar
poison flags. It reads the emitted predecessor selection, parallel copies,
scalar selects and return guard in both modes. A two-lane i8 probe has a
missing low lane on the direct edge and a missing high lane on the other.
A second probe overwrites the high lane after the merge. Z3 checks the
trap decision and every defined result for both predecessor choices, both
lane selections and arbitrary input bytes. Four mutations per emission
test the flag, operand and selection checks. This covers the two named
control-flow shapes with sufficient fuel, without quantifying over other
vector widths, loops or generated backends.

### Unsigned widening products

[The widening checker](../proofs/wide.py) obtains 15 Rust entries from the
translator in each mode. Three take two scalar words. Twelve build two
four-lane vectors from eight independent words and return one selected lane.
For each lane, Z3 checks that concatenating the returned high and low words
recovers the full unsigned product, and that the third result equals the
truncation of the product XOR its logical right shift by 64. An integer
bound rules out overflow of the widened multiply for every pair of u64s.

The checker reads the emitted register assignments and the high-word shift
from the generated runtime. It checks the 64-bit mask and bitcast templates.
Changing that shift, crossing vector lanes or altering an XOR operand must
produce a counterexample on a fixed witness. The equivalence checks leave
all input words unconstrained. They cover these straight-line entries with
sufficient fuel. They exclude memory accesses, arbitrary i128 operations
and compilation of the resulting Rust to machine code.

[The wide memory checker](../proofs/wide_memory.py) extracts the second
word's displacement from the decoder. It checks both emissions of a copy
through a 16-byte stack slot, the little-endian bytes stored in both places
and the returned high word for all 128 input bits. With a valid writable
allocation and sufficient fuel, two 64-bit accesses fit exactly when all
16 bytes fit. The proof includes signed GEP overflow, preservation of the
allocation ID and all initialization masks. A store can update only the
low word before a trap if 8 to 15 bytes remain. This check does not
establish caller-visible rollback, allocation success or read-only access.

### Floating point

- [Predicate checks](../proofs/float.py) extract the 16 predicate expressions
  from the runtime and both emissions. The evaluator widens binary32 to
  binary64 before comparison. Generated Rust compares at the original
  precision. Each path must agree with classification using raw sign
  and magnitude bits. Zeros of either sign compare equal. NaNs select
  the unordered truth-table bit.
- [Conversion checks](../proofs/conversions.py) compare truncation followed
  by the half-open range check with the smallest representable bit-pattern
  cutoffs for both signs, both precisions and 64 integer widths. All 256
  acceptance domains include infinities, NaNs and signed zero. For the
  vector guard, another 128 checks truncate binary32 directly instead
  of widening it first. The binary64 formula is shared. This checks
  the guard. The Verus residue lemma shows that a representable integral
  value decodes correctly after reduction modulo the destination width,
  assuming the language conversion implements that reduction.
- [LLVM identity checks](../proofs/roundtrip.py) compile the actual generated
  Rust through rustc for each emission mode. The wrapper passes exact fuel
  and enables aggressive inlining to expose the operation. Its entire
  optimized body must be one expected instruction and its return. The 84 exact scalar
  checks cover fadd, fsub, fmul, fdiv, frem, fneg, llvm.fma, sqrt, floor, ceil, trunc, round, precision changes
  and signed/unsigned 8, 16, 32 and 64-bit integer conversions to each
  precision. The check rejects reordered operands, extra instructions and
  fast-math flags. FMA must still be one fused operation. Another 168 exact checks use two-lane vectors.
  Each places independent symbolic operands in one lane and the constant
  one (zero for casts) in the other lane, then extracts the selected scalar result. Both
  lanes, precisions and emission modes are checked. Twelve additional
  scalar and vector checks require
  nearest-even rounding. They allow either llvm.roundeven or llvm.rint
  under the default rounding mode with unobservable exception flags.
  Each check rejects a substitution of llvm.round, which breaks even ties. It trusts LLVM, the Rust compiler
  and their intrinsic implementations. It does not compare NaN payloads
  or prove a hardware implementation of rounding.

  Another 24 probes check seeded floating-point addition and multiplication
  reductions over two, three and four independent lanes. The return must be
  the last link in a straight chain beginning with the seed. Each step may
  commute its two operands, but it must combine the prior result and the
  next lane without reassociation or fast-math flags. A negative control
  duplicates a lane instead of consuming the next one.

### Integer division and remainder

[Division identity checks](../proofs/division_identity.py) compile emitted
Rust wrappers with exactly two fuel units. For each of `sdiv`, `udiv`,
`srem` and `urem` at i8, i16, i32 and i64, the optimized LLVM body must
contain the original operation with divisor 3, 5 or 7 followed by a return
of that result. Both emission modes give 96 comparisons in total.
The checker validates any inferred return range and rejects a changed
opcode, reversed operands and a different divisor in a known-good body.

These checks trust rustc and LLVM. They exclude variable divisors,
exceptional division, non-native widths and multi-operation graphs.
An exploratory i4 wrapper retained extra masks and sign extension, so
a single-instruction identity check would not apply.

The [generated Kani harness](../scripts/prove-generated.sh) separately
checks variable i8 divisors in both emission modes. For arbitrary u64
argument words and budgets, it compares the four entries with Rust's
checked byte operations. It checks high-bit truncation, the two-instruction
fuel threshold and exact errors, including fuel exhaustion before an
arithmetic trap. Zero divisors and signed minimum divided by minus one
follow Remelt's trap policy. These cases do not define LLVM behavior.
The harness covers single-operation entries, with unwind bound 32.

### Guest pointer arithmetic

[The address proof](../proofs/address.py) extracts the production GEP
calculation after signed index interpretation. Its input is an arbitrary
i64, including the minimum. For every guest token and every target stride
up to 64 bits the intermediate product and sum fit i128. The function
accepts precisely the mathematical results in the signed 32-bit range
and returns that offset with the original allocation ID. This does not
establish that the allocation is live or that the offset is dereferenceable.
Kani checks signed index interpretation separately.
The path lemma composes these steps for arbitrary finite lists of resolved
strides and signed indices. Every prefix must fit, even when a later
index cancels an earlier overflow. Parsing and layout selection remain
separate obligations.

For nested array GEPs, the same proof extracts the parser's checked
array span calculation. For every count and stride it succeeds exactly
when their mathematical product is at most 16 MiB and returns that
product. A two-index model then uses the extracted GEP implementation
to step by whole rows and individual elements. It checks zero-row
elision, the signed 32-bit range after each displacement, the exact
final offset and preservation of allocation identity. A later displacement
cannot undo an earlier overflow. This covers a pair of steps given the
resolved element stride and signed indices. It does not prove that the
frontend correctly resolves every layout or emits the full index chain.

### Private atomic operations

[The symbolic executor](../proofs/atomic.rs) runs the actual decoder and
optimizer on 1,054 cases and rejects any unexpected instruction. For each
of four widths, Z3 checks the old value, final memory and both projections
of compare-exchange as applicable. All supported default-scope orders
are covered for the thirteen integer RMW kinds, strong and non-spurious weak compare-exchange, load,
store and fence. Pointer operations are checked on the guest
  representation. Float and double transfers check bit preservation.
  The state is a single initialized writable cell at a
valid address. The proofs assume no guest sharing, enough fuel and the
[documented memory contract](atomics.md). They provide no synchronization
guarantee for multiple guests.

## Mathematical models

- [SSA and poison](proof-ssa.md) cover staged PHIs, switch-label mapping,
  select, freeze, shift guards and the least closed set of flagged registers. [Dominance](proof-dominance.md) states
  the graph and indexing hypotheses. The extracted parser checks include
  use validation and temporary register allocation.
- [Calls](proof-calls.md) model guest token separation and continuation
  state. A boundary regression exposed different errors for an invalid
  target at full depth. The interpreter now checks depth first, like the
  emitted code. The regression checks depths 62, 63 and 64 in both engines.
- [Memory](proof-memory.md) models allocation identity, retirement,
  initialization, disjointness, copies, resize, byte loops, checked
  arithmetic and commit. Extracted checks cover post-lookup bounds and
  exact read-only global slices. [Layout](proof-layout.md) treats offsets and
  alignment. Models do not establish every implementation precondition.
- [Overflow flags](proof-overflow.md) cover signed and unsigned add,
  subtract and multiply. [Division](../proofs/division.rs) characterizes
  integer quotient and remainder by decomposition, magnitude and sign,
  shows exactly when the signed quotient overflows, and justifies the
  positive-divisor specialization within the signed i64 range. This
  argument uses mathematical integers and assumes Rust truncation semantics.
- [Promotion](promotion-proof.md), [range lemmas](../proofs/pack.py) and
  [finite trace simulation](proof-translation.md) cover local rules and
  composition when the stated step relation holds. The simulation theorem
  does not establish that every decoded LLVM function satisfies the relation.

## Trust boundary

The obligations do not imply end-to-end equivalence of arbitrary LLVM
programs. Parsing and ABI validity, the connection between separate
mathematical models and all concrete implementations, external tools and
host resource isolation need independent justification. The [security
contract](../SECURITY.md) remains in force. No machine proof is claimed
for operating-system isolation or guest concurrency. The current design
has no shared guest scheduler to model with Loom.

## Additional translation and boundary checks

The [byte branch](byte-proof.md) and [two-input C](pair-proof.md) checks
compare actual emissions with native outcomes. See [guest library
transitions](libc.md), [stateful traces](instances.md), [the C package](c-abi.md)
and [Loom interleavings](loom.md) for the separate boundary obligations.
Run the Loom crate with its own lockfile. Its dependency graph stays out
of the translator and emitted libraries.

```sh
cargo test --locked --manifest-path verification/loom/Cargo.toml
```

### Sign bits and positioned buffers

The generated sign harness compares raw f32 and f64 results against
integer remainder and signed comparisons in both emission modes. It
checks every argument bit pattern and budget for these four functions,
including zero and NaN payloads. The borrowed-load harness also moves
the buffer token to argument one and requires identical traps for the
same arbitrary load address, with the base token returned on success.

### Two invokes with a shared cleanup

The generated harness compares the complete Rust source for a diamond
with two local invokes and a PHI against an independent call-and-branch
module in both modes. Equal source includes identical execution and fuel
paths for all arguments to that pair. A changed right-hand argument must
break equality. This is translation validation for one closed pair. It
does not establish support for throwing calls or unwinding.

[Per-module translation validation](translation-validation.md) compares integer LLVM functions with optimized consumers of the generated fixed entries. It requires a defined input and rejects unsupported instructions.

### Floating point classification

[The classification proof](../proofs/fpclass.py) extracts the decision
expression from the guest runtime. For binary32 and binary64 it compares
the result for arbitrary input and mask bits against the ten independent
IEEE categories, distinguishing quiet and signaling NaNs by the high
fraction bit. The parser admits only the low ten bits of a constant mask.
This proof concerns classification of raw bits, excluding any preceding
floating-point computation.
