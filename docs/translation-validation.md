# Translation validation for an input module

Run this on trusted local files with a compatible LLVM toolchain, rustc
and Z3. Build Remelt first with Ohm locally or Cargo in CI. The input
is an ordinary, unedited LLVM assembly module.

```sh
clang -O2 -S -emit-llvm probe.c -o probe.ll
python3 -B proofs/validate.py target/debug/remelt z3 probe.ll
python3 -B proofs/validate.py target/debug/remelt z3 probe.ll --function choose
python3 -B proofs/validate.py target/debug/remelt z3 loop.ll --max-blocks 20
```

A successful default invocation checks every definition, in source order,
in both default and optimized emission. Use the optional function selector
to check just one entry in the original module. With an explicit input,
`--optimized-only` checks only the optimized emission. This makes no
claim about default emission. Check the process exit code.
The script prints each result as it becomes available and may subsequently
fail on a different entry.

## Claim

For every vector of u64 input words for which the LLVM function has a
defined integer return, the optimized Rust consumer of its generated entry
at maximum fuel returns the zero-extended LLVM bit pattern. The reference
uses each parameter's declared low bits. The consumer receives the entire
u64 vector. The checker requires at least one defined input for each entry.

1. Read one snapshot for both LLVM and Remelt. Assemble and disassemble
   the reference with LLVM. Run Remelt
   on the unmodified snapshot for each requested mode.
2. For a fixed entry, check the generated name constant. When only name
   dispatch is available, use the public `run` interface with a compile-time
   name. Encode each ASCII byte as a Rust string escape.
   Compile the generated Rust and a fixed-arity consumer with rustc at
   optimization level 3. Pass `u64::MAX` as fuel and encode a successful
   return as a zero-extended u128. Encode traps as 2^64 so no valid value
   can mask a trap. Reject a consumer with residual memory accesses,
   panic calls, unknown calls or any unrecognized instruction.
3. Independently parse the typed reference and consumer LLVM graphs. Build
   a bit-vector formula using edge predicates for branches and simultaneous
   PHI selection. Track poison through arithmetic, casts, comparisons and
   the selected arm of each select. Exclude immediate undefined behavior
   such as division by zero on an executed path. Require defined target
   behavior wherever the reference returns a defined value.
4. Ask Z3 for a defined input, then for one with an invalid or different
   target result. Require SAT followed by UNSAT. A timeout, unsupported
   form or unexpected answer fails validation.

## Loops and proof of coverage

By default the verifier processes acyclic graphs in topological order.
For cyclic graphs supply `--max-blocks N` with N from 1 through 256. This
counts all visited basic blocks, including entry and return. The verifier
tracks separate path environments and reads PHI operands simultaneously
from each predecessor snapshot. It requires an additional UNSAT answer
before the domain and equivalence checks. No live source path may pass
the bound. No target path for a defined source input may pass it either.
This proves coverage for that input module and limit. Increasing N can
help if the optimized consumer uses more blocks than the source.
Exploration above 2,048 block visits per graph fails without a result.

## Private stack storage

The reference can contain private entry-block `alloca` objects of type
i8, i16, i32 or i64 and fixed arrays of these types, up to 4 KiB each.
Every element is identified by its allocation and byte offset. A store
replaces its bits and poison condition. A load reads the last value
written through any alias of that element. The allocation and offset
must guarantee the declared alignment. Each load must follow a store
on every incoming path. At an acyclic join, the checker
retains only slots initialized on all predecessors. It selects their bits
and poison conditions with the same edge guards used for PHI nodes.
With a block bound each path has a separate copy of the current store.
A repeated load in a loop reads the most recent write on that path.

The checker follows constant GEP chains using either a scalar stride
or a zero array index followed by an element index. It accepts i32 and
i64 indices, including negative steps back into the same object. Every
intermediate address must stay in the allocation or one byte past its
last byte. A one-past address cannot be dereferenced. GEPs require
64-bit default pointer indices and unpadded scalar strides. Loads and
stores must cover whole elements of the original type. Uninitialized
reads, variable indices, partial overlaps, volatile or atomic accesses
and pointer escapes are outside the model.

The input goes to Remelt unchanged. This covers a stack-backed dispatcher
when rustc can eliminate all storage, and a promoted fixed entry when
Remelt can eliminate it. The checker still rejects residual memory
operations in the consumer. A control compares two slots and an
overwrite against a register-only expression, then requires a mismatch
for the result of reading a stale value. Further controls check a
conditional overwrite against a register select and a loop against the
closed form of its increments. They reject a missing initialization on
one branch, stale loads and a bound that misses the second iteration.

### Fixed arrays and aliases

The [field fixture](../tests/fields.ll) uses a negative GEP to reach
a previously written element, overwrites it and reads its neighbor.
The checker compares the source with an independent expression for
`(x ^ y) + y` modulo 2^16. A stale read yielding `(x ^ y) + x` must
give a counterexample. Other controls reject uninitialized, one-past,
out-of-bounds, partial and over-aligned accesses and incompatible layouts.

```sh
python3 -B proofs/validate.py target/debug/remelt z3 tests/fields.ll
cat > elements.c <<'C'
unsigned elements(unsigned a, unsigned b) {
    unsigned t[3];
    t[0] = a;
    t[2] = b;
    return (t[0] + t[2]) ^ t[0];
}
C
clang -O0 -S -emit-llvm elements.c -o elements.ll
python3 -B proofs/validate.py target/debug/remelt z3 elements.ll --optimized-only
```

In a local Clang 19 and Ohm run both emissions passed for the field
fixture. The 12-byte array passed for optimized emission. Its default
consumer retained memory operations and could not be validated.
Reducing the array to two elements and replacing index 2 by 1 passed
in both modes with a one-block bound.

### Private struct fields

The reference also accepts named, unpacked structs containing naturally
aligned i8, i16, i32 and i64 fields. A struct containing i64 needs explicit
64-bit ABI alignment for that type in the module layout. Aggregate
alignment overrides, nested records, bit fields with partial accesses
and packed structs are outside this model. The checker rounds each
field offset to its alignment and the final size to the largest alignment.
Only a whole field at its exact byte offset may be read or written.

A struct GEP uses a zero object index and a constant i32 field number.
The same field can be reached through a scalar GEP using its byte offset.
The built-in example writes the second field through both aliases. In
a struct containing i8 and i32 the second field starts at byte four.
The validator requires a counterexample for the stale first write in
both acyclic and bounded execution. It rejects padding, wrong widths,
one-past accesses, insufficient alignment, mismatched record types,
invalid field numbers and packed layouts. It separately checks a layout
with both internal and trailing padding.

This Clang 19 example passed in both emission modes with Ohm. The check
uses the unmodified LLVM module.

```sh
cat > record.c <<'C'
struct Pair { unsigned char tag; unsigned value; };
unsigned record(unsigned x, unsigned y) {
    struct Pair p;
    p.tag = (unsigned char)x;
    p.value = y;
    return p.value ^ p.tag;
}
C
clang -O0 -S -emit-llvm record.c -o record.ll
python3 -B proofs/validate.py target/debug/remelt z3 record.ll
```

### Reproduce the private-slot checks

The first input comes from this C source at Clang 19 optimization level
zero. Pass the complete compiler output directly to the validator.

```sh
cat > slot.c <<'C'
unsigned sum(unsigned a, unsigned b) {
    unsigned r = a + b;
    return r ^ (a >> 3);
}
C
clang -O0 -S -emit-llvm slot.c -o slot.ll
python3 -B proofs/validate.py target/debug/remelt z3 slot.ll
```

The second input is hand-written LLVM assembly with one private object.
It isolates the write followed by a read from the same address.

```sh
cat > stack.ll <<'IR'
define i32 @slot(i32 %x, i32 %y) {
  %p = alloca i32, align 4
  store i32 %x, ptr %p, align 4
  %v = load i32, ptr %p, align 4
  %r = add i32 %v, %y
  ret i32 %r
}
IR
python3 -B proofs/validate.py target/debug/remelt z3 stack.ll
```

Both examples use the public name dispatcher in default mode and the
fixed entry after promotion in optimized mode. The no-file CI invocation
also includes a hand-written two-object case with a repeated store.
Success at maximum fuel leaves allocation limits and low-fuel behavior
to the separate runtime proofs.

## Scope and trust

The accepted graphs are closed and use scalar integer arguments
and returns of widths 1 through 64. Supported operations include arithmetic,
bitwise logic, shifts, division, remainder, integer extensions and truncation,
comparisons, min/max, select, branches, integer switches and PHI nodes.
A switch compares the selector at its declared width and sends any unmatched
value to the default edge. Poison in the selector invalidates that path.
When multiple edges from one predecessor enter the same successor, the
validator combines their guards and requires consistent PHI operands.
It uses the same rules for acyclic and bounded control flow.

For `llvm.bswap` and `llvm.bitreverse` the validator concatenates slices
in reverse order.
It sums individual bits for `llvm.ctpop` and selects the nearest set bit
for `llvm.ctlz` and `llvm.cttz`. A constant flag controls poison on zero
for the zero counts and on the signed minimum for `llvm.abs`. The call
result must also satisfy any accepted integer `range` attribute whenever
its value is observed. The checker handles specific flags including
`nsw`, `nuw`, `exact`, `disjoint`, `nneg` and
`samesign`. Other LLVM forms can require new rules. Rust optimization can
also introduce unsupported forms. Rejection alone does not imply a wrong
translation.

The trusted base includes LLVM parsing and verification, Rust compilation,
the checker and Z3. The proof covers a concrete entry on the current
host toolchain. It does not establish a theorem
about all modules, dynamic name dispatch, low-fuel behavior, native
calling conventions, externally visible memory effects or unwinding. Keep the independent
native differential tests and bounded fuel checks.

The no-file invocation used by CI checks a composed arithmetic function and
a branching function with a PHI, a counted loop, a switch with repeated
successors and a function combining all six unary intrinsics. It checks the
switch against a separate select expression in both directions and requires
a counterexample when one case constant changes. Two controls check that
changing either the leading-zero flag or the result range can invalidate
a translation at zero. The validator recompiles a deliberately changed
arithmetic emission and requires a counterexample for each mode. The controls also check
that a stricter target with latent poison is rejected and that poison in an
unselected arm does not invalidate the chosen value. An intentionally
insufficient loop bound must yield a live path even when comparing a
graph with itself.
