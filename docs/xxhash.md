# xxHash checksums

The [compatibility script](../scripts/compat-xxhash.sh) checks the
`XXH32`, `XXH64`, `XXH3_64bits_withSeed` and `XXH3_128bits_withSeed` entry points in [xxHash v0.8.3](https://github.com/Cyan4973/xxHash/tree/v0.8.3).
Run it from the repository root on x86-64 Linux with Clang 19, Rust
2024, mold, curl, tar and sha256sum. Set `CLANG` to select a compiler.
For offline use set `XXHASH_ARCHIVE` to the v0.8.3 codeload tarball.
The script checks the SHA-256 digest before extracting either source.

```bash
for mode in --interpret --whole --opt; do
    bash scripts/compat-xxhash.sh "$mode"
done
```

Clang compiles the original `xxhash.c` twice with `-O2`.
One compilation produces an object for the native oracle. The other
emits a 59-function LLVM module for Remelt. The script passes the entire
module to the parser and keeps strict memory checks enabled.

The native oracle reads four upstream tables in
`tests/sanity_test_vectors.h`. The 32-bit and two 64-bit tables each have 8,322
entries covering lengths 0 through 4,160 with two seeds per length.
The 128-bit table covers the same lengths with three seeds per length,
for 12,483 entries. The oracle checks
each result against the corresponding upstream value before supplying
the length, seed and result to the Rust driver. The two drivers generate
the bytes independently using the sequence in `tests/sanity_test.c`.
Both pass null for a zero-length input. The Rust driver stages
the requested prefix for other inputs and checks that it stays unchanged.
The 128-bit API has a separate result pointer in the guest calling
convention. The test compares both words in order and checks an eight-byte
guard separating the result from the input.

The interpreter runs the original and optimized modules. The other
modes compile standalone Rust with Remelt's optimization passes disabled
(`--whole`) or enabled (`--opt`). Each configuration checks 37,449
one-shot results. Across the four configurations this repeats the
same input set for 149,796 comparisons. User-provided secrets are outside
this check.

## Canonical bytes and ordering

The same script also runs 72 conversions per configuration. For each of
12 values it compares the canonical byte sequence with native C at 32,
64 and 128 bits, then decodes the bytes and checks the resulting words.
The checks include the bytes surrounding the destinations. Comparing
the encoded bytes before decoding catches matching errors in the two
directions.

All 144 ordered pairs of these values go through both `XXH128_cmp` and
`XXH128_isEqual`, for 288 comparisons per configuration. The cases
include equal inputs, values differing only in the low or high word,
unsigned sign boundaries and a non-symmetric byte pattern.

## Streaming checksums

The [streaming script](../scripts/compat-xxhash-stream.sh) uses the same
[verified archive and full module](../scripts/xxhash-source.sh). It checks
the reset, update and digest entry points for XXH32, XXH64, XXH3-64 and
XXH3-128. The native driver also compares each prefix with the matching
one-shot result before emitting an expected digest.

```bash
for mode in --interpret --whole --opt; do
    bash scripts/compat-xxhash-stream.sh "$mode"
done
```

Three nonzero seeds and two chunk schedules exercise empty updates,
partial blocks and transitions across 16, 32, 64, 128, 240, 256 and 1024
bytes. Each stream reaches 4,161 bytes. The same state storage is reset
between streams. The script checks return codes, the input, guards around
the 128-bit result and the state bytes before and after each digest.

Per configuration there are 24 resets, 528 updates and 528 digest
comparisons. XXH3 uses the seeded reset with its secret stored inside
the state. This avoids preserving a pointer to a previous guest allocation
when staging the state for the next call. The test does not exercise
allocation APIs or user-provided secrets.
