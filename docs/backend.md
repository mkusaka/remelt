# Safe Rust emission

The input contract is a module validated by the frontend. Programmatic construction
of invalid IR bypasses those checks. Generated libraries forbid unsafe code, require
only the Rust standard library and export a common dynamic entry point.

```rust
pub fn run(name: &str, args: &[u64], fuel: u64) -> Result<u64, String>
```

Arguments and results are bit patterns truncated to the declared width. A void
return yields zero. Each free call has fresh memory, so a pointer does not grant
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
scalar operations, including arithmetic, comparisons, conversions, fused
multiply-add, selects, no-ops and a return.
Private scalar slots promoted to register copies can enter this path. No-ops
consume fuel even when they emit no Rust expression.
Other modules go through the acyclic and general selection described below.
These thresholds bound the size of local arrays. Their performance on large
functions has not been established.

Inside a mixed module without globals the general backend specializes scalar entry points
with 2 to 64 reachable blocks, at most 128 registers and no calls or memory
operations. All blocks must be reachable, with no edges into the entry block.
A depth-first traversal orders blocks in reverse postorder. For acyclic
functions this gives a topological ordering independent of source layout.
Each edge stages all incoming PHI values before assigning them. Eligible
[power-of-two-stride self-edges](counted-loops.md) precharge their full visit count
and use a Rust range. If all remaining edges are forward, nested labeled
blocks represent targets in reverse order. A break skips directly to the
target's fuel check. The resulting function has no program counter.
For remaining cycles the emitter wraps the guards
in a Rust loop. An uncollapsed self-edge or backward edge
updates the destination and continues the loop. Forward edges fall through
to the selected guard. Each iteration must enter at least one block and
charge its fuel, even when the guest loop has no exit. The fixed-arity
path uses stack registers and no guest machine. Cycles that require
a dispatcher retain guard checks, especially for nested loops. When every function qualifies, the emitter omits the
dispatcher and shares one implementation between regular calls and buffer
calls. Internal calls retain the general path. See the
[measurement](compat.md).

When a whole module uses straight-line scalar functions or a complete register-only
plan, the emitter leaves out the memory machine, heap allocator, pointer
arithmetic and dispatcher. It shares the exact masking and sign-extension
helpers with the interpreter. Unsigned division and remainder use checked Rust operations directly on
masked operands. A call to a shared arithmetic helper pulls in
the arithmetic family together so floating-point and integer conversions
keep their dependencies. The [size recheck](recheck.md) measures this change.

All strategies charge a lowered block's instruction count on entry, including PHIs and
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
are installed once per [instance](instances.md) or free call. Their IDs
occupy the upper half of the ID space. Every byte costs one unit of fuel.

A virtual pointer packs a 32-bit allocation ID and a
signed 32-bit byte offset. Removing an allocation never recycles its ID during
the same run. Checked GEP arithmetic rejects offsets outside the representable
range. Loads and stores also check the live allocation and byte range. Storage is
little-endian with per-byte initialization state. A staged host buffer begins
fully initialized, so the general machine uses a private byte vector. When an
operation needs optional cells, the machine converts that allocation once,
preserving each existing byte as initialized. A copied uninitialized cell then
remains uninitialized at the destination. Loading any uninitialized byte
traps. The optional [C ABI](c-abi.md) passes scalars, staged byte
values and opaque host-side handles by value. No native pointer becomes
a guest address. These checks do not establish general LLVM provenance.
Alignment metadata does not introduce host pointer operations.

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

The ignored `affine_benchmark` compiles two optimized standalone executables. An
unused second function forces the general backend for the same arithmetic
kernel. Each variant uses the median of seven runs of one million calls, checks
the result sum and hides the function name and input from constant propagation.
With Ohm 1.100.0-18 and mold on Linux x86-64, an early run measured 1.49 ns per
scalar call and 3.71 ns per general call. This includes name dispatch. The tiny
kernel and different module composition limit the comparison. No speed claim
against Clang or a real library follows from this experiment.

To repeat with the local Ohm toolchain selected on PATH, run its Cargo frontend
as follows.

```sh
cargo test --locked --offline --release --test generated affine_benchmark -- --ignored --exact --nocapture
```

## Buffer interface

All backends export
`run_with_buffer(name: &str, bytes: &mut [u8], args: &[u64], fuel: u64)`.
It supplies a virtual pointer as argument zero, followed by the scalar args.
Pass the length explicitly if the guest expects it. The caller must select
a function with a pointer in the first position. In the general backend a fresh allocation stores a
copy of the input. A successful call copies the initialized result back after
charging one fuel unit per byte in each direction. An error leaves the caller
buffer unchanged.

In a module without globals, an eligible read-only entry can access
initialized input directly as an immutable slice. This path checks virtual
allocation IDs and ranges and charges both transfers. Any possible store,
allocation or guest call keeps the full buffer adapter. See
[the proof scope and measurements](compat-search.md).

An eligible entry also exports `BUFFER_NAME_N`, an inline `buffer_N`
and its positional variant `buffer_at_N::<POS>`.
N is its zero-based function index. The first argument is the immutable
slice. The fixed-size second argument contains the remaining guest words.
`buffer_N` inserts the guest pointer at slot zero. For a key, a pointer
and a length, use `buffer_at_N::<1>(input, &[key, len], fuel)` with N
replaced by the function index. An invalid position returns an argument
count error after input fuel and memory checks. The caller must select
the slot matching the guest signature. See the
[positional search comparison](positioned-search.md).
For an LLVM function with a pointer and one index, a caller can write

```rust
pub fn byte(input: &[u8; 128], index: u8) -> u8 {
    translated::buffer_0(input, &[u64::from(index & 127)], 259).unwrap() as u8
}
```

The budget here covers two transfers of 128 bytes and a three-instruction
body with one GEP, one load and a return. The actual signature returns
`Result<u64, &'static str>`. Callers with variable sizes or lower fuel
should propagate errors. The [cross-crate regression](../tests/zero_copy.rs)
requires a fixed-length single-byte probe to compile to exactly one load
and zero calls, branches, stores or stack allocations in optimized LLVM IR.
This check caught a non-inlined GEP helper in the initial implementation.
It makes no such claim for general sizes and offsets.

The complete acyclic backend keeps the same buffer interface. It handles
only scalar code and cannot access buffer contents. It supplies the same
first-allocation token, enforces the argument and memory limits and charges
both byte costs in the original order. It skips copying the unchanged bytes.
Straight-line scalar modules also expose `run_with_buffer`, including when
Clang eliminates the only load from a pointer argument. The adapter builds
the argument array on the stack and invokes the fixed-size scalar entry.
It checks the incoming transfer cost before execution and the outgoing
cost only after a successful return. It never reads or copies the byte
slice. The [scalar buffer tests](../tests/scalar_buffer.rs) compare fuel,
trap precedence and guest pointer bits with the interpreter and compile
a standalone C caller against the generated static library.

[The scalar transfer proof](../scripts/prove-scalar-buffer.sh) checks a
three-byte slice, an arbitrary u64 input narrowed to i8, and an arbitrary
fuel budget against the actual emitted adapter. It distinguishes fuel
exhaustion before the five instructions, a division trap during execution,
and fuel exhaustion at the outgoing transfer. A successful result also
checks the virtual allocation token. Kani 0.69.0 verified the harness at
unwind 12 with zero failures among 546 checks, including 10 unreachable.

## Optimization decisions

The optional optimizer folds constant integer operations. A trapping expression
stays in the program. Stack promotion requires a call-free module and straight-line
functions, constant offsets into private slots, matching store and load widths
and no observable addresses. Each slot read becomes a value selection. Removed
instructions become no-ops to preserve the block budget. The source generator
can then select its allocation-free scalar path. Input modules with general
aliasing keep checked guest memory.

## Fixed-arity Rust calls

A module lowered entirely by the straight-line backend exposes an inline
`entry_N` for every function. The direct branch and loop backend exposes the same API for
functions eligible for its direct path. Modules with globals and dispatcher-only
functions use the dynamic API. In mixed modules a straight-line function
can stay on the dispatcher. N is the zero-based function position in the
translated module. `NAME_N` identifies the corresponding LLVM symbol.
Check names when regenerating because linking or compiler upgrades can
change function order. These are Rust interfaces with bit-pattern arguments.

For a single i32 affine function returning 5x + 11, a consuming crate can use

```rust
pub fn affine(x: u32) -> u32 {
    affine::entry_0(&[u64::from(x)], 3).unwrap() as u32
}
```

The fixed array makes arity a type constraint. The static entry returns
`Result<u64, &'static str>`, including fuel exhaustion and arithmetic errors.
The dynamic API retains explicit name and argument checks.

Run `bash scripts/direct-cost.sh` on x86-64 Linux to compile a separate
consumer crate and compare its assembly instructions with handwritten
wrapping Rust. Both probe functions disable their own inlining so the
compiler emits each body. Inlining of their callees is still allowed.
The local Ohm 1.100.0-18 optimized build emitted the same three instructions
in both cases, LEA, ADD and RET. No calls remained. The generated source
initially measured 1,278 bytes after adding the fixed entry, compared with 1,152 bytes
in the [earlier size experiment](recheck.md). The [e85560d check](candidate-e85560d.md)
measured 1,299 bytes with the debug translator and optimized consumer.
This comparison uses a
constant sufficient budget and one specific function. It does not establish
zero overhead for variable budgets, guest memory or dynamic dispatch.

## Direct loop diagnostic

The loop test in `tests/generated.rs` checks the triangular example and a
parallel PHI swap for 0 through 128 back edges. The exact budgets are
6 + 7n and 8 + 6n. One unit less must fail. The test also checks that a
loop without an exit traps when its budget runs out.

A local x86-64 Linux diagnostic compiled the triangular example plus an
unused single-block `unreachable` function to keep both paths available.
Using Ohm 1.100.0-18, mold and rustc -O, three alternating batches of
10,000 calls measured 70–449 ns per call to `entry_0` and 2,226–8,053 ns
per call to `execute` with a fresh machine. Each call used black-boxed
input 128 and budget 902. Both paths summed to 82,560,000 per batch.
The shared host was under load. These ranges are diagnostic only.

## Unsigned range simplification

The optional optimizer stores one conservative upper bound per SSA register.
Arguments derive bounds from bit width. Truncation and zero extension bound
the result by the narrower width. A constant AND operand bounds the result
by its unsigned masked value. A missing fact, including a loop PHI, gets
the full 64-bit range. The pass simplifies only comparisons with a right
constant strictly above the known upper bound. It leaves signed comparisons,
the defining instructions and control flow alone. Each replacement costs
one instruction, preserving fuel and any earlier traps.

Verus checks the mask inequality and the six unsigned/equality outcomes in
`proofs/pack.py`. These lemmas assume the operand bound and valid typed SSA.
They do not prove the parser or pass implementation. The optimization suite
compares execution for all byte inputs, budgets immediately below and at the
block cost, equality at the threshold and a signed negative control.

## Limiting dispatcher size

The original full LZ4 emission placed all basic blocks in one function.
Compiling that source exited with status 137 on the shared development
host. A reduced reachability experiment passed, but discarded uncalled
functions. For modules above 256 blocks or 4,096 instructions in total,
the dispatcher emits separate Rust helpers for groups of at most 32
blocks within each function. The instruction threshold also covers
dense transforms such as the [scaled JPEG kernels](libjpeg.md). Each helper takes the
active guest frame by value and returns either the next frame or the
top-level result. Calls still use the explicit caller stack. A group
boundary does not add a fuel charge. PHIs read the predecessor frame
before committing assignments. The regression includes two adjacent
calls before a group boundary, a PHI immediately after it and budgets
of exactly 264 and 263 units.

## Forward branches and checked unsigned division

[The Verus model](../proofs/forward.rs) checks the equivalence of scanning
every guard and jumping directly to its selected rank, for any strictly
forward graph and arbitrary block state transitions. Return and trap both
transfer to a terminal rank. The block action includes fuel and staged PHIs.
The proof assumes the same action on both paths and a valid forward order.
It also checks the depth of the destination label. Four obligations passed.
[The generated-code regression](../tests/counted_loops.rs) compiles a
64-block chain with an early exit and checks skipped traps, PHIs and exact
fuel boundaries. The generated Kani harness in `scripts/prove-generated.sh`
checks a smaller branch with arbitrary input words and budgets.

The [calendar benchmark](compat.md) ran with 500 repeats per sample in
`scripts/compat.sh --bench-direct` for 10,000,500 calls each. This local
diagnostic used Clang 19.1.7, Ohm 1.100.0-18 and mold on Linux x86-64.
Checksums agreed for all nine rounds in each run. Each cell reports
median process CPU nanoseconds per call with range in parentheses.

| Emission | Native | Dynamic | Fixed entry |
| --- | ---: | ---: | ---: |
| Guards | 13.33 (6.91–53.76) | 14.89 (5.61–33.08) | 23.33 (11.63–39.10) |
| Labels | 14.11 (7.32–83.27) | 8.47 (5.92–43.63) | 9.80 (4.03–24.66) |

The runs were separate and the ranges overlap. A standalone fixed-entry
consumer with fuel 1,000 retained 11 LLVM branch instructions in both
cases under rustc -O. The compiler could eliminate many guards on its
own. The measurements do not establish a speedup or native parity.

For a single function `q` returning unsigned i32 division of two i32
arguments, the standalone Rust source shrank from 8,366 to 1,311 bytes.
Compiling this consumer appended to the library with
`rustc --edition=2024 --crate-type lib -O --emit llvm-ir` previously
retained a call into the binary arithmetic dispatcher. The direct version
emitted one zero check, a conditional i32 division and a merged result
with no calls.

```rust
pub fn consume(a: u32, b: u32) -> u32 {
    entry_0(&[a.into(), b.into()], 2).unwrap_or(0) as u32
}
```

[The regression](../tests/unsigned_division.rs) exercises checked quotient
and remainder for seven widths, including all byte pairs, width truncation
to a zero divisor and budget failure before arithmetic. The
[unsigned division lemma](../proofs/division.rs) bounds the quotient by
the dividend and the remainder by the positive divisor, so a successful
result already fits the masked width.

## Integer extrema

The scalar emitter compares masked operands for unsigned extrema and
sign-extended operands for signed extrema. The signed operation's result
is masked back to the declared width. The same rules apply to lanes of
fixed-width vector min/max and their integer reductions. The
[template checks](formal-verification.md#integer-templates) include four
intrinsics at each of 64 widths.

For one function `pick` calling `llvm.umax.i32` on two arguments, the
local standalone Rust source shrank from 10,466 to 3,367 bytes. A
consumer passing two unknown u32 words and fuel 2 to `entry_0` previously
retained a call to the binary-operation helper, two stack allocations
and a failure path. Appending this function and compiling with
`rustc --edition=2024 --crate-type lib -O --emit llvm-ir` under
Ohm 1.100.0-18 reduced the body to `llvm.umax.i32` and a return.

```rust
pub fn probe(x: u32, y: u32) -> u32 {
    entry_0(&[x.into(), y.into()], 2).unwrap() as u32
}
```
