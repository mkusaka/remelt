# Runtime model checking

Kani executes the properties in [src/proofs.rs](../src/proofs.rs) against
the same Rust helpers used in generated programs. The cargo-based CI
entry point is `cargo kani --lib`. For a standalone replay use Kani 0.69.0
with the matching Rust toolchain and run the following from the repository
root. Set `KANI` to the verifier executable when it is named differently.

```sh
bash scripts/prove-arithmetic.sh
bash scripts/prove-arithmetic.sh --harness division_matches_checked_bytes
bash scripts/prove-vector.sh
```

The arithmetic script copies the unmodified runtime and proofs into a
temporary Rust 2024 crate. It accepts standalone Kani options. The vector
script uses the selected Ohm frontend locally or the official Cargo in CI
to build the CLI unless `REMELT` points to an existing binary. It checks
two separate emitted crates.

## Quantification and reference models

The runtime uses u64 carriers even for narrower values. Unless stated
otherwise, widths range from 1 through 64 and carriers are unconstrained.
The widened reference mask uses a u128 power of two. Signed comparisons
in the reference flip the declared sign bit and compare in unsigned order.

| Harness | Inputs and assertion | Unwind override |
| --- | --- | ---: |
| mask_matches_power_of_two | Low-bit mask for each width | default |
| sign_extension_matches_twos_complement | Signed interpretation via subtraction of the modulus | default |
| integer_extensions_preserve_the_low_byte | Sign extend u8 to 64 bits, truncate and zero extend | 10 |
| integer_casts_across_all_widths | Every strictly narrowing truncation and strictly widening zero or sign extension | 12 |
| byte_arithmetic_wraps | All byte pairs, wrapping add, subtract and multiply | 10 |
| modular_and_saturating_sums | Add and subtract modulo the width, unsigned saturation at either endpoint | 12 |
| wide_products_are_modular | Multiplication at widths 16, 32 and 64 against the low bits of a full u128 product | 12 |
| logical_operations_and_extrema | AND, OR, XOR, signed and unsigned minimum and maximum | 12 |
| integer_comparisons_use_declared_sign_bit | Equality, inequality and all eight ordering predicates | 12 |
| division_matches_checked_bytes | All byte pairs, signed and unsigned division and remainder against checked Rust operations | 12 |
| division_traps_at_every_width | Any dividend with zero divisor and signed minimum with divisor minus one, both division and remainder | 12 |
| byte_shifts_reject_oversized_counts | All byte pairs against checked Rust shifts | 10 |
| shifts_use_the_masked_count | Three shift kinds with masked operands, explicit sign fill and oversized-count errors | 12 |
| bit_counts_and_reversal_at_every_width | Population recurrence, first and last set bit and bitwise reversal for arbitrary masked inputs at widths 1 through 64 | 14 |
| unary_byte_operations_respect_width | Low byte, absolute value, population count, leading and trailing zeros, bit reversal | 12 |
| checked_abs_and_byte_swaps | Checked absolute value including overflow, byte swaps at 16, 32, 48 and 64 bits and rejection at other widths | 12 |
| bitcasts_and_float_signs_preserve_payloads | Arbitrary u32 input and output widths for bitcast acceptance and masking, fneg bit patterns at 32 and 64 bits including NaN payloads | 12 |
| word_offset_cannot_change_allocation | All guest tokens, signed 32-bit indices and stride four | default |
| wide_gep_offsets_are_checked | All guest tokens, signed 64-bit indices and stride eight | default |
| pointer_tokens_round_trip_and_order | 64-bit pointer casts, equality and unsigned less-than within one allocation | 16 |
| pointer_ordering_and_width_guards | Width guards on pointer casts, inequality, unsigned LE, GT and GE, reject ordering distinct allocation IDs | 16 |
| fuel_charges_are_atomic_and_exact | All u64 budgets and costs, unchanged budget on failure and exact exhaustion | 4 |

The population count check uses the zero base and the recurrence
`count(x) = (x & 1) + count(x >> 1)`. Every shift of a nonzero finite word
decreases it, so these equations uniquely determine the answer. The
leading and trailing zero checks locate the outermost set bits. For
reversal the harness compares an arbitrary in-range output bit with
the mirrored input bit and checks that higher bits are clear.

Both offset harnesses check the exact low 32 bits and unchanged high
32 bits on success, and rejection outside the representable offset range.
The fuel harness checks state through subsequent charges. An unwind
override bounds loop and recursion expansion. A default entry uses the
tool's defaults. These are bounded checks with unwinding assertions enabled.

## Emitted two-lane fixture

The vector fixture inserts two arbitrary bytes into distinct lanes, swaps
them, computes lane-wise unsigned saturating differences, adds different
wrapping constants, extracts both lanes and packs the result. The harness
`saturated_lanes_are_independent` checks the public generated entry against
two scalar byte computations for every pair. Both default and optimized
runs use fuel 100 and unwind 16. The fixture overwrites both poison lanes
before reading them.

## Limits

The properties concern Remelt's return values and trap choices. They do
not model LLVM poison propagation, prove the parser or optimizer correct,
or justify optimizations outside the fixtures. In particular, a signed
minimum divided by minus one is checked against Remelt's error policy.
Byte division results do not establish successful division results at
larger widths. Bit-preserving conversions and sign changes say nothing
about rounding in floating-point arithmetic. Token checks do not establish
allocation liveness, memory isolation or pointer provenance.

## Development evidence

Standalone Kani 0.69.0 with CBMC 6.11.0 on x86-64 Linux verified the
22 runtime harnesses in batches of 16, 5 and 1 with zero failures. All three
batches used runtime Git blob `fbb1c253d62f6a39fa0c9e49bc0b5e481c542753`.
The second batch appended five harnesses to the unchanged first set,
producing proofs blob `515da23386d4e8572c8ebc0eb790744e91f63818`.
The final batch verified the population recurrence and bit positions.
A second experiment compared the population count to the sum of eight
byte counts. Both passed locally. The recurrence is retained because it
requires only the zero base and a shift, without a byte-count oracle.
The standalone script also replayed the wide GEP harness separately.
The vector CLI built locally with Ohm and mold emitted two crates.
Kani verified one harness per crate, with no failures. As elsewhere,
unreachable checks in the verifier output are not additional coverage.

The product check uses a full u128 intermediate so the reference never
overflows, even for two maximal u64 operands. This was the slowest of
the selected runtime checks on the shared development machine, taking
about 291 seconds of reported verification time. Compare proof durations
only under similar load and solver versions.
