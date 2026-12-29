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
