# Safe Rust emission

The input contract is a module validated by the frontend. Programmatic construction
of invalid IR bypasses those checks. Generated libraries forbid unsafe code, require
only the Rust standard library and export a common dynamic entry point.

```rust
pub fn run(name: &str, args: &[u64], fuel: u64) -> Result<u64, String>
```

Arguments and results are bit patterns truncated to the declared width. A void
return yields zero. Each invocation has fresh memory, so a pointer does not grant
access to an array owned by the caller. No function accepts a host address.
Names appear as escaped Rust string literals, and only numeric indices identify
registers and basic blocks. Treat generated source as a crate root.

## Execution choices

For general control flow the program counter is a tuple of function ID, block ID
and continuation offset. Guest calls suspend the current frame and enter a new
frame. A return frees the callee's stack allocations, restores the
caller and resumes after the call. This keeps guest recursion off the native call
stack. PHI operands are staged in a reusable buffer before registers are updated.
The predecessor is preserved across call continuations.

A small scalar-only module without globals uses a direct match on its entry point and a fixed
array of registers. Successful execution needs no heap allocation, frame stack or
block dispatcher. The current threshold is at most 128 functions with at most
128 registers each. Every function must have a single block containing only
unary or binary operations, comparisons, integer conversions, selects, no-ops
and a return.
Private scalar slots promoted to register copies can enter this path. No-ops
consume fuel even when they emit no Rust expression.
Mixing in any other function selects the general backend for the whole module.
These thresholds bound the size of local arrays. Their performance on large
functions has not been established.

Inside a mixed module the general backend specializes scalar entry points
with 2 to 64 acyclic blocks, at most 128 registers and no calls or memory
operations. A topological pass orders blocks independently of source layout.
Each edge stages all incoming PHI values before assigning them. A block guard
and a checked fuel subtraction replace repeated dispatcher visits. Cycles
fall back to the general dispatcher. When every function qualifies, the emitter omits the
dispatcher and shares one implementation between regular calls and buffer
calls. In mixed modules, the buffer API and internal calls retain the general
path. See the [measurement](compat.md).

All strategies charge a block's instruction count on entry, including PHIs and
the terminator. A continuation does not charge again. Bulk copies and fills also
consume one unit per byte before they access memory. Fuel bounds guest instruction
counts, with no guarantee on wall time or the cost of individual instructions.

## Bulk intrinsics

Copies validate the complete source and destination ranges before the first
write. Disjoint allocations are borrowed with `split_at_mut`. A single allocation
uses `copy_within`, so movement supports overlapping ranges without snapshotting
a potentially large buffer. Non-moving copies reject partial overlap. Both
preserve uninitialized bytes exactly. Zero-length operations leave pointer
operands untouched. A fill initializes every byte it writes.

## Memory contract

The [guest heap](heap.md) survives individual returns. Read-only constants
are installed once per invocation before entering the function. Their IDs
occupy the upper half of the ID space. Every byte costs one unit of fuel.

A virtual pointer packs a 32-bit allocation ID and an
unsigned 32-bit byte offset. Removing an allocation never recycles its ID during
the same run. Checked GEP arithmetic rejects offsets outside the representable
range. Loads and stores also check the live allocation and byte range. Storage is
little-endian with an initialization flag per byte. Loading any uninitialized byte
traps. This is a restricted model with no host ABI, external pointer binding or
general LLVM provenance guarantee. Alignment metadata does not introduce host
pointer operations.

The default limits are 16 MiB of live guest payload, 65,536 live allocations,
16,384 registers per function in the frontend, 64 active frames and 32 MiB of generated source.
The source size check rejects oversized output, but does not bound peak compiler
RSS. Guest bytes exclude metadata, initialization flags, registers, temporary
buffers and the host allocator. Use independent process limits for compilation
and execution of untrusted programs.

## Evidence and limitations

The standalone tests compile generated Rust with warnings denied. They cover
parallel PHI swaps, caller memory accessed by a callee, two call continuations
in one block, depth exhaustion, fuel exhaustion, signed comparisons and 65,536
inputs to a scalar arithmetic kernel. The interpreter and generated code share
arithmetic and memory helpers, so agreement alone cannot validate those helpers.

The ignored `affine_benchmark` compiles two optimized generated libraries. An
unused second function forces the general backend for the same arithmetic
kernel. Each variant uses the median of seven runs of one million calls, checks
the result sum and hides the function name and input from constant propagation.
With Ohm 1.100.0-18 and mold on Linux x86-64, one local run measured 1.49 ns per
scalar call and 3.71 ns per general call. This includes name dispatch. The tiny
kernel and different module composition limit the comparison. No speed claim
against Clang or a real library follows from this experiment.

To repeat with the local Ohm toolchain selected on PATH, run its Cargo frontend
as follows.

```sh
cargo test --test generated -- --ignored --nocapture
```

## Buffer interface

The general backend also exports
`run_with_buffer(name: &str, bytes: &mut [u8], args: &[u64], fuel: u64)`.
It supplies a virtual pointer as argument zero, followed by the scalar args.
Pass the length explicitly if the guest expects it. The caller must select
a function with a pointer in the first position. A fresh allocation stores a
copy of the input. A successful call copies the initialized result back after
charging one fuel unit per byte in each direction. An error leaves the caller
buffer unchanged. The scalar-only backend has no buffer entry point.

## Optimization decisions

The optional optimizer folds constant integer operations. A trapping expression
stays in the program. Stack promotion requires a call-free module of straight-line
functions, direct accesses to fixed small slots, matching store and load widths
and no observable addresses. Each slot read becomes a value selection. Removed
instructions become no-ops to preserve the block budget. The source generator
can then select its allocation-free scalar path. Input modules with general
aliasing keep checked guest memory.
