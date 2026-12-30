# Fixed numeric vector lowering

The frontend represents each fixed vector as a list of scalar operands. It
checks the original SSA definition, lane type, count and dominance before
returning a module. The interpreter and generated Rust then share the scalar
instruction set. This expands the accepted inputs without requiring unsafe
intrinsics or a specific host SIMD extension. Hardware vectorization is up
to the Rust compiler.

| Operation | Accepted forms |
| --- | --- |
| Shape | 1 through 16 lanes of i1, i8, i16, i32, i64, float or double |
| Values | Vector registers, `zeroinitializer`, typed numeric lists, numeric splats |
| `insertelement`, `extractelement` | In-range integer literal or scalar integer register |
| `shufflevector` | Equal input shapes and a constant i32 mask, including splats and changes of lane count |
| PHIs | Matching fixed shapes, including references on loop backedges |
| Reductions | `llvm.vector.reduce` with add, mul, and, or, xor, smin, smax, umin or umax. Ordered fadd and fmul take an explicit scalar start. |
| Comparison and selection | Integer icmp and floating fcmp predicates produce i1 lanes. Select takes a scalar i1 or a matching i1 vector and two matching vectors. A missing mask lane poisons that lane. Only the chosen arm contributes poison. |
| Binary | Integer add, sub, mul, and, or, xor, shl, lshr, ashr, udiv, sdiv, urem and srem under the defined-execution contract |
| Floating arithmetic | fneg, fadd, fsub, fmul, fdiv and frem at the original precision without fast-math flags. Lane-wise fabs, copysign, sqrt, ceil, floor, trunc, round, roundeven, fma and fmuladd follow the scalar contract. These operations propagate missing inputs only within the affected lane. |
| Repartition | bitcast between fixed numeric vectors of equal total width or to and from an equal-width scalar integer or floating value up to 64 bits |
| Casts | Lane-wise zext, sext, trunc, uitofp, sitofp, fptosi, fptoui, fpext and fptrunc with equal lane counts and compatible widths |
| Intrinsics | abs, ctlz, cttz, ctpop, bitreverse, bswap (16/32/64 bits), funnel shifts, signed and unsigned saturating add/sub and signed or unsigned min/max with matching operand shapes |
| Memory | Plain load and store using consecutive little-endian lanes of at least eight bits, or 8 or 16 packed i1 lanes |

Fixed vectors of one through sixteen default-address-space `ptr` lanes
support plain loads and stores, `insertelement`, `extractelement`,
`shufflevector`, scalar or masked `select`, PHIs, `zeroinitializer` and
`icmp eq` or `icmp ne`. Comparisons use scalar pointer equality in each
lane and return an i1 mask. Ordered comparisons and reinterpretation as
integer lanes remain unsupported. A load snapshots all lanes before a
following store, even for overlapping ranges. See the [pointer vector
tests](../tests/guest_copies.rs).

On x86-64 Linux, `llvm.x86.sse2.pslli.q` and `llvm.x86.sse2.psrli.q`
shift both 64-bit lanes using one unsigned 32-bit count. A count of
64 or more clears both lanes. The [native comparison](../tests/vector_funnel.rs)
checks both directions for 0 through 256 and the largest 32-bit count.

An all-poison input or a typed list with individual poison elements may
seed an insertion or serve as an unused shuffle operand. Insertion and permutation can preserve a missing lane.
A vector PHI transfers each lane and its poison flag from the same predecessor.
An overwrite or an unselected arm can discard that flag. Returning a selected
poison value traps in the checked execution model.
A poison mask element makes just that output lane missing. In particular,
Clang can create a vector with an unspecified head before inserting the
preceding word and applying a three-operand funnel shift. Shift counts
for funnel shifts are reduced modulo lane width. Ordinary shifts poison only
the lanes with oversized counts. Division by zero and signed division
overflow trap. Floating-to-integer casts truncate before checking
the half-open integer range. NaN, infinity and out-of-range inputs poison
only the corresponding output lane. A valid lane can still be extracted. The [native tests](../tests/vector_funnel.rs) exercise
17,152 records with four lanes each at four integer widths.
A true poison flag on abs, ctlz or cttz applies only to the exceptional lane.
The unary integer intrinsics abs, ctlz, cttz, ctpop, bswap and bitreverse
preserve missing lanes. A missing operand in an integer, pointer or
floating comparison produces a missing mask element at that position.
A masked select can still use the other lanes. See the
[partial vector tests](../tests/vectors.rs) for overwrites and rejected
observations. A statically missing lane still prevents direct extraction
of that lane, reduction, integer division or remainder and vector stores.
Integer add, sub, mul, bitwise logic and shifts propagate missing values
only within the affected lane. A missing shift count has the same effect.
Unsupported cases include vector parameters, returns, scalable vectors, reassociated reductions,
atomic access and volatile access. Scalar GEP can address the first byte.
For direct stack slots and fields of unpacked named records, numeric
vectors with a power-of-two storage size from 1 through 128 whole bytes
use the default LLVM vector alignment. Explicit vector alignment
overrides disable this path. A GEP can address a whole vector or a
byte-addressable lane. Packed i1 lanes have no separate byte addresses.
The [Clang fixture](../tests/indexed.c) uses a vector union at -O0
and dynamic lane operations with integer bitcasts when optimized.

The [Clang example](../tests/lanes.c) uses four binary32 or two binary64
lanes in consecutive vectors. The [test](../tests/floating.rs) compiles
the same source at -O0 and -O2 with contraction disabled. For each level
it compares all bytes of 2,560 records to native execution in both
engines, before and after optimization. The inputs include signed zero
and non-integral ratios. These examples make no claims about NaN payloads.

Lane temporaries count against the function register limit. Vector expansion
may add at most 65,536 instructions per module. Fuel is charged after
lowering. Memory operations check each lane. For a failed store the guest
can have partially updated staging memory. The host buffer is committed
only on successful return. Tests in [vectors.rs](../tests/vectors.rs)
exercise overlapping unaligned ranges, saturated subtraction, lane order,
wrapping arithmetic, malformed operands and transactional failure.

## Upstream check

Clang 19.1.7 LZ4 v1.10.0 with default vectorization passed frontend
validation at -O2 and -Os on x86-64 Linux (53 and 54 definitions).
The [round-trip script](../scripts/compat-lz4-roundtrip.sh) with
`LZ4_VECTORIZE=1` also extracts the internal `LZ4_renormDictT` function
using matching `llvm-extract`. Set `LLVM_EXTRACT=llvm-extract-19` if needed.
It requires the four-lane saturating subtraction intrinsic in that routine.

The local generated Rust check set the 32-bit stream offset to 2^31 and
used a one-byte next input to trigger renormalization. The 4,096 dictionary
entries straddled the subtraction threshold. Every output lane matched
unsigned saturating subtraction and the stream offset became 65,536.
This fixture targets the pinned implementation and layout. Its synthetic
stream state is independent of the native compression oracle.


## Loop-carried values and reductions

For a vector PHI, the decoder allocates one scalar PHI per lane. A
register operand initially names the whole source vector and records
its use on the original predecessor edge. After decoding all blocks the
decoder checks matching shapes and resolves each pending lane to its
scalar source. This allows loop backedges to name later definitions.
The decoder checks the predecessor list and dominance using original
control flow. Extra PHI inputs count against the module's scalar
expansion budget. The backend stages all scalar PHIs before any
destination writes, including vector lanes that exchange values.

Floating reductions start with the scalar seed and round once for each lane, including the first. A single lane still performs one floating operation. Fast-math flags are rejected.

The supported integer reductions fold lanes in index order, preserving
the declared bit width after each operation. All nine operations have
associative bit-pattern semantics. A one-lane reduction returns that
lane and costs one instruction. The compiler rejects mismatched return
types, overload suffixes, calling conventions and unresolved poison.

[The Kani harness](../scripts/prove-vector.sh) uses two wrapping i8
lanes and a three-bit counter incremented by two. With arbitrary byte
seed, byte bound narrowed to i3 and u64 fuel, both generated modes
checked the exact XOR result, the four-unit setup and exit cost plus
eight units per visit, and rejection for all unreachable odd bounds.
The [stride proof](counted-loops.md) covers arbitrary power-of-two
steps for total loops. Loads remain fallible and retain per-visit
fuel checks.

[The native regression](../tests/counted_loops.rs) compiles ordinary
unsigned reductions with Clang, including the default vectorizer at
`-O2` and `-O3`. One case XORs an arithmetic sequence. Five more fold
an array with sum, product, bitwise AND, OR and XOR. The harness checks
lengths zero through 65, including scalar tails. Both translations,
the interpreter, the fixed read-only view and the full guest machine
must agree with native execution. A separate overlength request must
trap on the guest side. No out-of-bounds request is passed to C.


## Array kernels

The byte and word kernels in [counted_loops.rs](../tests/counted_loops.rs)
cover signed and unsigned minima and maxima, byte intensity, signed byte
integration, sum of squares, dot products and a writable affine transform.
At `-O2` and `-O3`, Clang 19 emitted lane-wise min/max intrinsics and
extension before multiplication, including `nuw nsw` on the product of
two extended bytes. As for scalar arithmetic, promises on valid LLVM
input do not generate overflow traps. Sign extension, zero extension
and truncation preserve the lane count.

For each of nine kernels, each length from zero through 65 and both
translation modes, the test compares the 32-bit result and all 520
input bytes after return against native execution. The interpreter
and standalone Rust must match. The writable transform must also leave
the input intact when a final out-of-range element traps. That request
runs only in the generated sandbox.

A second packed-lane proof in [the vector harness](../scripts/prove-vector.sh)
widens two arbitrary bytes using both signs. It clamps, truncates, reduces
and packs the extrema in both emission modes. This checks interactions
between the casts and reductions under a fixed budget of 100.

## Alignment-dependent copies

The [musl copy check](../scripts/compat-copy.sh) consumes the unchanged
memcpy source at revision `0784374d561435f7c787a555aeab8ede699ed298`.
On Clang 19 the -O2 module shuffles a poison first element, overwrites
it, then applies `llvm.fshl.v4i32` with counts 8, 16 and 24. Earlier
translation stopped at the poison mask. The -O0 and -O2 generated C
packages each passed 8,256 calls through the region API with lengths 0
through 128 and eight source and destination alignments each. Each call
checked the returned destination offset and every byte of the 320-byte
region against native musl. The disjoint ranges respect memcpy's contract.
The [lane tests](../tests/vector_funnel.rs) exercise both directions,
including dynamic counts, against Clang and a wide integer oracle.


## Bit layout

The least significant bit of lane zero comes first. Repartitioning splits
words with logical shifts and truncations or joins zero-extended words
using shifts and disjoint OR. Whole vectors need no host integer of their
aggregate width. Packed memory uses one little-endian byte or word and
rejects partial bytes. These operations require concrete lanes.

The [symbolic lane test](../tests/repack.rs) parses 1392 source, target
and result lane combinations including one-lane vectors. It tracks each
bit through the lowered instructions as a distinct variable or constant
zero, rejects overlapping OR inputs and checks the original position of
every result bit. This covers the scalar lowering for these straight-line
fixtures under ordinary bit-vector semantics. It assumes the scalar
instructions are implemented correctly and excludes poison and memory.
[Execution tests](../tests/vectors.rs) exercise packed memory, lane order
and short buffers separately.

### Runtime indices

Register indices are unsigned and compared after truncation to their input
width. A dynamic extract selects the requested lane or produces poison.
An insertion with an out-of-range register index poisons every result lane.
An unselected poison lane may remain unused, including through a scalar
select. The usual eager guards still apply to index computations and other
consumers. Constant out-of-range indices fail during parsing. The fixed
lane limit also bounds the number of comparisons and selects.

### Pointer lane routing

The [routing fixture](../tests/new_ir/pointer_lanes.ll) creates two
allocations, reverses their order, applies scalar and per-lane selection,
joins two paths with a vector PHI and dereferences a dynamic lane.
The native comparison runs 256 inputs under Clang, the interpreter and
standalone generated Rust. The [symbolic check](../proofs/pointer_mask.py)
reads the emitted assignments for this fixture and checks which allocation
reaches the load for all 32-bit inputs and arbitrary distinct non-null
allocation tokens. Changing the branch threshold, lane bit, selected
pointer or poison guard must yield a counterexample. This assumes
successful allocation, sufficient fuel and the documented memory model.
It checks the chosen address before the load, not the native allocator.
