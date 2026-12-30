# Two-slot promotion

[The executable check](../scripts/prove-promotion.sh) emits a function that
stores to two private i32 slots, captures the first load, overwrites that slot
and reads both locations. The original value must survive, the second slot
must remain independent and the last load must see the update. The expected
result is the wrapping sum of the XOR of the two arguments and the second
argument. Both allocations must disappear from optimized code.

A local trial including the unoptimized dispatcher and allocator directly in
the symbolic harness exceeded 220 seconds. The retained Kani 0.69 check covers
the optimized entry for arbitrary u32 arguments and u64 fuel with unwind 12.
It passed 93 checks including four unreachable. The success condition compares
the result as an Option and therefore does not constrain the error string.
The compiler reported unsupported foreign calls and caller locations outside
the reachable proof path.

The executable also checked 262,144 calls across both generated variants,
all pairs of repeated-byte words and budgets 10 and 11. These finite checks
include the exact error string. They complement the symbolic optimized result.
No universal proof for the original dispatcher or the transformation follows.

## Store forwarding over arbitrary finite traces

[The Verus model](../proofs/slots.rs) relates a map from slot to stored
bits with a map from slot to immutable SSA name. All names have a stable
value. A write updates exactly one entry in each map. A read compares the
initialized sets, then the bits from the memory map with the current SSA
name's value. On the first uninitialized read the trace stops. Induction
on the remaining events handles arbitrary finite lengths and numbers of
slots. On Verus 0.2026.12.27.fb52791, `verus proofs/slots.rs` reported
three verified obligations and zero errors.

The model assumes distinct private slots, valid normalized operands of
one width per slot, successful allocation and no aliasing through another
instruction. It abstracts away the admission scan, byte layout, resource
failure, other instructions and execution of generated Rust. A proof of
the model does not establish these assumptions for the compiler.

The [correspondence test](../tests/slots.rs) exercises actual parsing and
promotion on 320 deterministic traces over five slots and five bit widths.
For each of 32 generated events after initialization it checks that a load
selects the most recent source register, and that allocations and stores
become no-ops. It checks all 42 rewrites, block length and the accumulated
result with exact and one-short budgets before and after optimization. All 1,280
executions passed with the local Ohm frontend and mold.

## Constant-offset aliasing

The pass resolves each constant GEP with the runtime's checked offset
arithmetic and identifies a field by allocation register, byte offset
and bit width. It accepts individual allocations up to 4 KiB and up to
1 MiB in total per function. Every touched byte records its owning field.
At most eight ownership checks are required per store. A differently
sized write or partial overlap aborts the entire plan before any IR
mutation. A read must match the exact start and width of an existing
owner. This handles different GEP chains with the same final address,
including negative indices. Unknown indices, invalid offsets, escaping
addresses and uninitialized reads keep the checked machine.

[The field model](../proofs/fields.rs) proves that an admitted store
preserves ownership of existing fields and cannot overlap a different
owner. It also checks interior overlap and width bounds. It assumes a
valid starting ownership map. The [actual optimized entry](../scripts/prove-fields.sh)
is checked by Kani for arbitrary 16-bit input pairs and all fuel budgets.
The [fixture](../tests/fields.ll) reads via a negative GEP alias, overwrites
through it, and checks the neighboring field. [Regression tests](../tests/slots.rs)
compare unoptimized results and check that rejected plans leave the entire
function untouched. As for scalar promotion, the theorem assumes the
original private allocations fit the guest resource budget.

## Extracted field checks

[The Z3 comparison](../proofs/promotion.py) reads the allocation limit,
packed GEP comparison, width rounding, end bound and both field mismatch
predicates from the optimizer. It checks the lookup keys, update loop
and forwarded value against the expected Rust statements. The arithmetic
model starts after successful GEP evaluation. A signed offset packed
into the low word passes the promotion check exactly from zero through
the slot size, including one-past. A positive-width access still has to
fit the slot.

For widths 1 through 64 the model expands up to eight byte visits and
compares them against an arbitrary existing field. A matching root and
overlapping interval produce a visit. A store rejects any such owner
with a different starting byte or bit width, even for equal rounded
lengths. Assuming the ownership invariant above, a matching load at
the first byte identifies the owner of every byte to be read. Nine
negative controls cover altered source guards, a missing root check and
a skipped byte. The model assumes valid SSA, a private base and an
accurate map before each step. It does not prove escape analysis or
the complete module rewrite.

## Cross-crate structural check

[The consumer test](../tests/zero_copy.rs) requires ten successful
rewrites in the field fixture and no generated guest machine. It builds a
second crate against the generated rlib, passes two unknown u16 arguments
and constant fuel 13, and inspects optimized LLVM IR. The current x86-64
Ohm build emits one i16 XOR, one wrapping i16 ADD and a return. The gate
rejects surviving loads, stores, stack allocation, calls or branches.
Variable budgets and unpromotable layouts can require checks or memory.

## Allocation identity across calls

A private stack address need never escape for its allocation to affect
the next guest pointer ID. When any dynamic allocation remains after
planning, the pass retains all original allocation instructions. It
can still forward proven loads and remove private stores and GEPs. This
preserves the allocation watermark across successful instance calls.
The [session regression](../tests/generated.rs) alternates a private slot
call with a heap allocation and checks the exact returned tokens before
and after optimization and in compiled Rust.

[The scope check](../proofs/private_slots.py) reads the admitted
instruction arms and the `Val` fields of the corresponding IR variants.
It enumerates all 30 combinations of private and nonprivate operands of
the admitted scalar operations and return. It also checks the special
store, load and constant-GEP patterns against the expected source. The
check assumes that the slot table correctly identifies private registers.

For each interpreter arm that can issue a dynamic ID, the check extracts
whether the module is rejected or the instruction is counted. Z3 compares
the final removal guard with the absence of any other allocation site for
arbitrary nonnegative site counts. The argument assumes a distinct planned
entry for each private alloca, with no duplicates. It covers successful
allocation and traces within the available resources. Three operand
mutations and six allocation mutations must be detected.
