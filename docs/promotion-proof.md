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
