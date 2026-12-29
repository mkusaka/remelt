# Checked layout and address arithmetic

Run `verus proofs/layout.rs` from the repository root. Verus
`0.2026.12.27.fb52791` reported **15 verified, 0 errors**. The
[model](../proofs/layout.rs) follows natural, unpacked storage in
[the parser](../src/parser.rs) and byte offsets in
[the runtime](../src/runtime.rs).

The premise-free `layout_witness` checks a two-field record with internal
padding and instantiates the projection theorem on the second array element.

## Record construction

A field is summarized by its byte size and alignment. The model accepts
positive sizes through 16 MiB, alignment in {1, 2, 4, 8}, and each
unpadded prefix ending within the size cap. These are the inputs and
successful size checks of `Storage::push_field`.

- `rounding` and `least` characterize the first aligned byte at or after
  the previous end. Padding is smaller than the alignment. Rounding an
  accepted size up cannot cross the cap because all alignments divide it.
- `prefix` and `field` induct over arbitrarily many fields. Each field
  starts at an aligned offset and ends within every prefix containing it.
  Even before the size check, the two bounded addends fit in 32 bits.
- `record` covers tail padding in `Storage::finish`. The completed stride
  is positive, bounded and divisible by every member alignment.
  `disjoint_fields` shows that distinct ordered fields cannot overlap.

## Array projection

Given a nonnegative base offset and an entire array fitting within the
cap, `array_field` proves that any in-range index and valid field yield
a field wholly inside the element and array. Stepping by record stride
then projecting the field agrees with one combined byte displacement.
Both steps fit the runtime offset representation.

For arbitrary signed i64 indices and scales through 16 MiB, `signed_delta`
bounds the absolute product by 2⁸⁷ and the sum with an i32 offset within
i128. The model accepts exactly representable i32 offsets. The bit-vector
lemma `distinct_bases` proves that replacing low words cannot merge
different high-word allocation IDs.

## Limits

Nested fields enter as already checked size and alignment summaries.
The proof assumes correct scalar ABI sizes, index sign extension and
selection of the intended fields and scales. It does not verify parsing,
type resolution, Rust's checked multiplication or the compiler's lowering.
A representable offset alone does not imply a live allocation or authorize
a load. Dereference bounds and lifetime checks remain separate.
