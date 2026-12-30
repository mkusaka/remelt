# zlib compression and expansion

On x86-64 Linux, use Clang and llvm-link 19, Python 3 with zlib, Rust
2024 and mold. To reuse an archive, set ZLIB_ARCHIVE to the v1.3.1
codeload tarball. The [shared loader](../scripts/zlib-source.sh) checks
the digest for both downloaded and local copies.

```bash
for mode in --interpret --whole --opt; do
    bash scripts/compat-zlib-inflate.sh "$mode"
    bash scripts/compat-zlib-roundtrip.sh "$mode"
done
```

Both scripts compile unchanged C translation units at -O2, link
bitcode, and parse the resulting LLVM assembly without editing it.
The interpreter mode checks both pass configurations. The other modes
compile standalone generated Rust with warnings denied, with the Remelt
optimization passes disabled and enabled respectively.

## Strict decoder

[Seven units](../scripts/compat-zlib-inflate.sh) provide 40 functions.
For 78 inputs the uncompress2 driver compares status, lengths and the
staged bytes with native C. Cases include truncated input, trailing
data, a bad checksum and short output buffers. This path keeps strict
uninitialized memory checks.

## Encoder and decoder with zeroed heap allocations

[Ten units](../scripts/compat-zlib-roundtrip.sh) provide 77 functions.
The native C oracle compresses and expands 72 inputs covering lengths
0, 1, 7, 33, 257 and 4096, three byte patterns and levels 0, 1, 6 and 9.
The driver checks the entire compress2 result against native bytes and
calls uncompress on the native stream, comparing lengths, expanded
bytes, input integrity and guard bytes.

Under the default policy the one-byte level-6 case traps when
deflate_slow copies match_start to prev_match before match_start has
been initialized. The driver explicitly selects [zeroed malloc](heap.md)
for this module in both engines. The comparison is conditional on that
choice. It does not establish equivalence for arbitrary allocator
contents, streaming APIs, custom allocators or the rest of zlib.
