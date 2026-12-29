# Overflow flags for aggregate intrinsics

Run `verus proofs/overflow.rs` from the repository root. Verus
`0.2026.12.27.fb52791` reported **19 verified, 0 errors** for
[the arithmetic model](../proofs/overflow.rs). The count includes helper
obligations. The model follows `overflow_call` in
[aggregate lowering](../src/aggregate.rs) for defined integer operands.

## Multiplication

For positive divisor `b`, write the nonnegative limit as `q*b + r` with
`0 <= r < b`. The quotient lemma proves that an unsigned magnitude `a`
exceeds `q` exactly when `a*b` exceeds the limit. The emitted divisor is
`max(b, 1)`. When `b = 0`, this substitution is correct only if the first
magnitude fits the chosen limit. Both callers prove this premise.

For width `w` in 1 through 64, let `H = 2^(w-1)`. Unsigned multiplication
uses limit `2H-1`. Signed multiplication uses `H` when operand signs
differ and `H-1` otherwise. The proof relates this test to the exact
integer product lying outside `[-H, H)`. For example, `MIN * 0` selects
the larger limit and passes, while `MIN * -1` selects the smaller limit
and signals overflow. No signed division is needed.

## Addition and subtraction

The integer proofs show one wrap suffices and prove the flag predicates
against exact range violations. Unsigned addition tests the wrapped sum
against the first operand. Unsigned subtraction compares the operands.
A separate bit-vector lemma proves the emitted XOR and AND sign tests
for arbitrary u64 payloads and any sign bit from 0 to 63, including the
sign difference used to choose the multiplication limit.

## Boundary

The proofs assume two's-complement decoding, correct width normalization,
unsigned magnitudes including the sign-bit pattern for `abs(MIN)`,
and faithful execution of the lowered arithmetic, comparisons and selects.
They do not verify the Rust instruction builder, register allocation,
the wrapped multiplication payload, or poison handling. The link from
the bit-vector sign bit to the mathematical signed value is an assumption.
