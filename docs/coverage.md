# LLVM instruction coverage

This inventory follows the [LLVM 19.1.7 instruction definitions](https://github.com/llvm/llvm-project/blob/llvmorg-19.1.7/llvm/include/llvm/IR/Instruction.def).
IDs 58 and 59 are internal pass placeholders, leaving 65 assembly opcodes.
The table uses assembly spellings. `subset` means at least one covered form
has an executable example. `reject` means the frontend rejects the opcode
itself. The totals (65 and 0) measure syntax categories, not program coverage
or proof of semantic equivalence.

Run `cargo test --locked --test contract` with the selected frontend. The test
reads the table below, checks unique IDs and mnemonics, and exercises each row.
A change in status requires an accompanying fixture. Accepted cases check
interpretation before and after optimization and source emission. Compilation
and native differential testing are separate checks in `tests/clang.rs`.
Negative tests retain the rejection diagnostics for Windows funclet
fragments without a valid scope or personality.

| ID | Opcode | Status | Family |
| ---: | --- | --- | --- |
| 1 | `ret` | subset | term |
| 2 | `br` | subset | term |
| 3 | `switch` | subset | term |
| 4 | `indirectbr` | subset | term |
| 5 | `invoke` | subset | term |
| 6 | `resume` | subset | term |
| 7 | `unreachable` | subset | term |
| 8 | `cleanupret` | subset | term |
| 9 | `catchret` | subset | term |
| 10 | `catchswitch` | subset | term |
| 11 | `callbr` | subset | term |
| 12 | `fneg` | subset | unary |
| 13 | `add` | subset | binary |
| 14 | `fadd` | subset | binary |
| 15 | `sub` | subset | binary |
| 16 | `fsub` | subset | binary |
| 17 | `mul` | subset | binary |
| 18 | `fmul` | subset | binary |
| 19 | `udiv` | subset | binary |
| 20 | `sdiv` | subset | binary |
| 21 | `fdiv` | subset | binary |
| 22 | `urem` | subset | binary |
| 23 | `srem` | subset | binary |
| 24 | `frem` | subset | binary |
| 25 | `shl` | subset | binary |
| 26 | `lshr` | subset | binary |
| 27 | `ashr` | subset | binary |
| 28 | `and` | subset | binary |
| 29 | `or` | subset | binary |
| 30 | `xor` | subset | binary |
| 31 | `alloca` | subset | memory |
| 32 | `load` | subset | memory |
| 33 | `store` | subset | memory |
| 34 | `getelementptr` | subset | memory |
| 35 | `fence` | subset | memory |
| 36 | `cmpxchg` | subset | memory |
| 37 | `atomicrmw` | subset | memory |
| 38 | `trunc` | subset | cast |
| 39 | `zext` | subset | cast |
| 40 | `sext` | subset | cast |
| 41 | `fptoui` | subset | cast |
| 42 | `fptosi` | subset | cast |
| 43 | `uitofp` | subset | cast |
| 44 | `sitofp` | subset | cast |
| 45 | `fptrunc` | subset | cast |
| 46 | `fpext` | subset | cast |
| 47 | `ptrtoint` | subset | cast |
| 48 | `inttoptr` | subset | cast |
| 49 | `bitcast` | subset | cast |
| 50 | `addrspacecast` | subset | cast |
| 51 | `cleanuppad` | subset | funcletpad |
| 52 | `catchpad` | subset | funcletpad |
| 53 | `icmp` | subset | other |
| 54 | `fcmp` | subset | other |
| 55 | `phi` | subset | other |
| 56 | `call` | subset | other |
| 57 | `select` | subset | other |
| 60 | `va_arg` | subset | other |
| 61 | `extractelement` | subset | other |
| 62 | `insertelement` | subset | other |
| 63 | `shufflevector` | subset | other |
| 64 | `extractvalue` | subset | other |
| 65 | `insertvalue` | subset | other |
| 66 | `landingpad` | subset | other |
| 67 | `freeze` | subset | other |

## Where the subset ends

- Scalar integer registers cover i1 through i64. Binary arithmetic masks to
  width. Signed and unsigned predicates use distinct comparisons. Integer
  extension and truncation require a change of width in the right direction.
  [Flat records and integer overflow pairs](aggregates.md) support constant field indices.
  Selected [fixed numeric vector forms](vectors.md) lower to scalar operations.
- Scalar float and double operate on raw 32-bit and 64-bit register bits.
  Floating comparisons cover all 16 standard predicates. Bitcast supports
  equal-width integer and floating pairs. Fast-math flags, constrained
  floating intrinsics and non-default rounding modes are outside the subset.
  Scalar `llvm.fma` and `llvm.fmuladd` count under `call` and always use
  fused semantics. Native `llvm.fmuladd` lowering may instead use two roundings.
  No guarantee is made about the payload of an arithmetic NaN.
- The intended execution model is little-endian with 64-bit default pointers.
  Explicit big-endian or 32-bit default pointer layouts fail validation.
  Missing layouts use the model above. The target triple also gates LP64 allocator calls.
  There is no general target ABI or complete DataLayout implementation.
- Stack slots support scalars, fixed one-dimensional arrays and a restricted
  set of flat literals and nested named structures. See [layout limits](frontend.md). Only
  i1/i8/i16/i32/i64, float, double and opaque pointers have storage rules. Addressing uses
  guest allocation IDs and bounded byte offsets. Pointer equality compares guest addresses.
  Unsigned ordering requires matching allocation IDs. Identity bitcasts are accepted.
  `ptrtoint` and `inttoptr` preserve 64-bit guest addresses. See the
  [address contract](frontend.md#guest-addresses). For an explicit x86-64 Linux
  flat layout, `addrspacecast` can cross between data address spaces 0 and 1. General provenance, aliasing and
  alignment promises are not verified. See [private-memory atomic operations](atomics.md). Volatile access is rejected.
- Calls resolve by name after module linking, with exact argument and return
  types for defined functions. Recognized intrinsic families and C absolute
  value shims and [heap operations](heap.md) are listed in [the frontend contract](frontend.md). Declaration
  lines do not authorize arbitrary native calls. Local indirect calls require a matching guest function token.
  Direct [variadic calls](frontend.md#variadic-calls) support a general-purpose
  register subset of SysV AMD64. Guest [exception dispatch](exceptions.md) covers scalar Itanium throws and x64 MSVC integer funclets.
- Control flow requires reachable blocks with explicit terminators and no
  edge back to entry. The decoder checks dominance and incoming phi edges.
  Switch lowering uses equality comparisons and branches. Fuel measures
  lowered operations, so a switch need not cost one unit. An
  [indirect branch](frontend.md#computed-goto) also performs explicit
  comparisons. An unlisted token reaches a trap.
- Execution assumes valid IR and satisfied semantic promises. Some attributes
  and flags, including `nsw`, `nuw`, `exact` and `inbounds`, are consumed
  without checking their preconditions. A scalar `freeze` preserves a concrete operand
  and selects zero for literal `poison` and `undef`. Scalar PHI and select inputs
  refine `undef` to zero. PHI inputs and select arms also accept explicit poison. The [shadow model](frontend.md#explicit-phi-poison) tracks it through selected scalar operations. Reaching the `unreachable`
  terminator raises a runtime error. General deferred poison semantics
  remain outside the contract. Oversized constant and variable integer
  shift counts create deferred poison. Division by zero still traps eagerly.
- Instruction diagnostics normally identify a line. Graph and module errors
  can lack one. Runtime errors such as exhaustion and uninitialized reads are
  distinct from translation errors. Successful parsing is not LLVM verification.

## Independent fixture comparison

Run the [comparison script](../scripts/opcode_fixtures.py) from a trusted
checkout on Linux with Python 3, matching LLVM 19 tools, mold and Rust.
Use Ohm locally. The script invokes the Cargo frontend on PATH with
`--offline --locked`. All build outputs use a temporary directory.
Set `CLANG` and `LLVM_AS` for versioned executable names.

```bash
python3 -B scripts/test_opcode_fixtures.py
python3 -B scripts/opcode_fixtures.py
```

The script uses the literal match arms in [contract.rs](../tests/contract.rs).
It assembles 60 Linux rows and five Windows rows in separate modules.
The Linux probes run natively under Clang -O2. The Windows probes
cross-compile to a COFF object, with native execution in the Windows
portability job. Both modules are translated with default and `--opt`
settings, compiled with rustc and executed. Each output must contain
the expected name and value per row in order.

The reader accepts only the current literal tuple and string syntax.
A change in syntax, a missing or duplicate fixture, a new or reclassified
opcode or a mismatched output fails the check. Before updating the table
digest, verify the LLVM definitions using [the drift check](drift.md)
and review which forms are supported. The digest uses the numeric table
rows in document order with a final LF after each row.

```bash
grep '^| [0-9]' docs/coverage.md | sha256sum
```

## Inventory recheck

On 2026-12-29 the SHA-256-verified LLVM 19.1.7 inventory matched all 65 IDs,
names and families. The fixture keys in `tests/contract.rs` matched the two
status sets exactly. The rejection tests verified all 12 unsupported opcode
diagnostics. The operand tests also include undefined vector and function
pointer registers. Their rejection does not exclude valid vector arithmetic
or local indirect calls.

A separate Linux x86-64 experiment placed each of the 53 positive bodies
in a distinct i8-returning function, plus the helper used by the call case.
The four memory rows share a body. LLVM 19.1.7 assembled the combined
module. Native Clang -O2 and compiled Remelt `--opt` output independently
matched all 53 expected returns. The unreachable fixture takes its safe
edge. These checks establish the fixture outcomes only.

The checked-in script subsequently passed all 53 rows in each of the three
modes with LLVM 19.1.7, Ohm 1.100.0-18 and mold 2.37.1 on x86-64 Linux.
All five offline tests of the reader and comparison checks passed.

On 2026-12-30 the computed-goto and variadic fixtures brought the total to
55 positive and 10 rejected opcodes. The same tool versions matched all 55
returns in all three modes. The variadic fixture uses a [guest wrapper](../tests/variadic.ll)
to run a real `va_arg` following `llvm.va_start`. Native replays use the
x86-64 Linux ABI. The five inventory checks and the ten rejection diagnostics
also passed.

The subsequent flat address-space fixture raised the inventory to 56
positive and 9 rejected opcodes. Its store through space 1 aliases a load
through space 0. All 56 expected results matched native Clang and both
Rust translation modes. All five inventory checks passed.

## Normal calls with C cleanup

A local direct `invoke` with an unreachable exceptional suffix adds
one covered form. The [frontend](frontend.md) accepts a normal edge
under the closed-world contract. No guest can raise a native exception.
The [Itanium scalar exception path](exceptions.md) additionally executes
`landingpad` and `resume`. The [shared probe](../tests/throws.ll) throws
37, runs a cleanup that stores 5, then catches the exception and returns
42. The same IR is linked against the native C++ runtime and compared
with the interpreter and both Rust emission modes. The five Windows
funclet opcodes have a [separate probe](../tests/funclets.ll) with the
same observable behavior and an MSVC-specific exception descriptor.
See [exception handling](exceptions.md) for the supported forms.
