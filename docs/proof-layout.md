# Checked layout and address arithmetic

Run `verus proofs/layout.rs` from the repository root. Verus
`0.2026.12.27.fb52791` reported **23 verified, 0 errors**. The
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

## Fixed arrays and record padding

The [global record decoder](../src/record_abi.rs) verifies a fixed
member's count and element type, decodes the array within the member
span and checks its exact byte count. It extends the accumulated bytes
with zeros up to the next field offset and again up to the full record
stride. The model takes the decoded field payloads as input. Each must
have exactly the size assigned by the layout.

- `resize_byte` shows that a zero-extending resize preserves the prefix
  and initializes every new byte to zero. `encoded_size` proves that
  appending the next payload gives the exact used extent of the prefix.
- `retained_byte` proves by induction that later fields preserve every
  byte of an earlier payload and the zero-filled gap before it.
  `record_image` includes final alignment, the complete record length
  and every byte of tail padding.
- `fixed_member` projects any byte of any in-range element of a fixed
  array. The scaled address agrees with the checked GEP and selects the
  same byte as the decoded payload. The member has a natural element
  size equal to its alignment and a span equal to count times size.

The [address extractor](../proofs/address.py) separately checks the
fixed-member branch of `global_record`. It substitutes the result of
parsing the count, a type equality key and a decoded byte slice for the
corresponding cursor operations. `fixed_payload` proves that the decoded
slice reaches the append exactly when the count parsed successfully
and matches, the type matches, the checked product fits the 16 MiB cap
and the slice has exactly that product's length. It also retains the
original byte sequence. The extractor checks the append and both
zero-filling resize calls.

`record_bounds` checks the extracted admission conditions separately.
The field offset must be at least the previous length and at most the
record size. The record must fit the budget. After the last append the
used extent must be positive and no larger than the record. Together
these checks bound the combined interior gap and tail padding whenever
the offset precedes or equals the final extent. These local results
assume successful decoding of the initializer tokens and do not prove
the behavior of the cursor or byte decoder.

[Boundary tests](../tests/fixed_members.rs) check constant bytes and
the stride of two padded records. They reject a changed count even
when the total byte extent is unchanged, a wrong element type and
truncated or excessive element lists. A record of exactly one MiB
fits the initial global budget. A preceding one-byte global leaves
room for the final payload byte but insufficient room for the padding.

Separate tests resolve forward references in an array of pointers and
exercise writes to neighboring elements in two guest instances. The
layout proof itself assumes decoded bytes. Name resolution and instance
isolation have a [separate model](frontend.md#global-indexing-and-explicit-guest-ownership).

## Limits

Nested fields enter as already checked size and alignment summaries.
The proof assumes correct scalar ABI sizes, index sign extension and
selection of the intended fields and scales. It does not verify parsing,
type resolution, Rust's checked multiplication or the compiler's lowering.
A representable offset alone does not imply a live allocation or authorize
a load. Dereference bounds and lifetime checks remain separate.
