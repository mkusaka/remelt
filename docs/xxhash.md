# xxHash one-shot checksums

The [compatibility script](../scripts/compat-xxhash.sh) checks the
`XXH32` and `XXH64` entry points in [xxHash v0.8.3](https://github.com/Cyan4973/xxHash/tree/v0.8.3).
Run it from the repository root on x86-64 Linux with Clang 19, Rust
2024, mold, curl, tar and sha256sum. Set `CLANG` to select a compiler.
For offline use set `XXHASH_ARCHIVE` to the v0.8.3 codeload tarball.
The script checks the SHA-256 digest before extracting either source.

```bash
for mode in --interpret --whole --opt; do
    bash scripts/compat-xxhash.sh "$mode"
done
```

Clang compiles the original `xxhash.c` twice with `-O2 -DXXH_NO_XXH3`.
One compilation produces an object for the native oracle. The other
emits a 19-function LLVM module for Remelt. The script passes the entire
module to the parser and keeps strict memory checks enabled.

The native oracle reads the two original tables in
`tests/sanity_test_vectors.h`. Each table has 8,322 entries covering
lengths 0 through 4,160 with two seeds per length. The oracle checks
each result against the corresponding upstream value before supplying
the length, seed and result to the Rust driver. The two drivers generate
the bytes independently using the sequence in `tests/sanity_test.c`.
Both pass null for a zero-length input. The Rust driver stages exactly
the requested prefix for other inputs and checks that it stays unchanged.

The interpreter runs the original and optimized modules. The other
modes compile standalone Rust with Remelt's optimization passes disabled
(`--whole`) or enabled (`--opt`). Each configuration checks 16,644
one-shot results. Across the four configurations this repeats the
same input set for 66,576 comparisons. Streaming state, canonical
conversions, XXH3 and 128-bit hashes are outside this check.
