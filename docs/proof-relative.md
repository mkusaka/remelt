# Relative table lookup

[The symbolic check](../proofs/relative.py) compares two descriptions of
a lookup. The [decoder](../src/relative.rs) starts with a null pointer,
then selects a target whenever the byte offset equals four times that
target's position. The specification instead checks alignment, divides
the unsigned offset by four and indexes the table if the quotient fits.

The induction invariant for a prefix of length `i` is that the accumulator
equals this specification on the prefix, with zero for invalid offsets.
Z3 checks the empty prefix and an arbitrary step from `i` to `i + 1` for
`0 <= i < 256`. The offset ranges over all 64-bit patterns. A function
from positions to 30-bit immutable global slots permits forward references
and duplicate targets. Each valid token concatenates the immutable tag,
slot and zero byte offset. The guard traps exactly on invalid offsets.
No byte key exceeds 1020. Changed stride and tag shift give counterexamples.

The check extracts the stride and pointer shift and checks the surrounding
instruction sequence. Its assumptions include successful name resolution
into the immutable range, fresh registers and successful allocation and
fuel checks. It does not verify parsing, relocation in a native linker,
or the lowerer's iteration order beyond the inspected source pattern.

A separate check decodes the emitted comparisons, selections and guard
for the [three-entry example](../tests/relative_tables.rs) with and
without optimization. It checks the pointer presented to the load and
the trap condition, assuming the runtime helper semantics. Mutating a
comparison key, a target or the null predicate must yield a counterexample.
The example's Rust tests also check the loaded bytes.
