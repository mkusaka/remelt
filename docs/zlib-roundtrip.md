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

The scripts compile unchanged C units at -O2 by default, link
bitcode, and parse the resulting LLVM assembly without editing it.
The interpreter mode checks both pass configurations. The other modes
compile standalone generated Rust with warnings denied, with the Remelt
optimization passes disabled and enabled respectively.

## Strict decoder

[Seven zlib units](../scripts/compat-zlib-inflate.sh) provide 40 functions.
A separate C driver adds one streaming entry point.
For 78 inputs the uncompress2 driver compares status, lengths and the
staged bytes with native C. Cases include truncated input, trailing
data, a bad checksum and short output buffers. This path keeps strict
uninitialized memory checks. Each mode also checks the two fixed
Huffman tables byte for byte. Python packs 512 length codes and 32
distance codes from the pinned `inffixed.h` as little-endian records.
The parser's global data and the generated machine's installed globals
must contain exactly one copy of each table.

The streaming driver starts a fresh `inflate` session for each test,
supplies a preset dictionary on request if available and calls
`inflateEnd` before returning. It exercises three input/output chunk
sizes (1/7, 11/1 and 512/512 bytes) with six cases each. These cover
a matching, missing or incorrect dictionary, truncated input, a
short destination and an ordinary stream without a dictionary.
The checks compare status and plaintext against the generated cases,
then compare both counters and the full guarded region with native C.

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

## Strict checksums

The [checksum driver](../scripts/compat-zlib-checksums.sh) links the same
ten unchanged units as the round-trip driver. It keeps uninitialized
memory checks enabled and calls eleven exported functions. To compare
both Clang optimization levels with native C, run

```bash
for level in 2 z; do
    for mode in --interpret --whole --opt; do
        ZLIB_OPT="$level" bash scripts/compat-zlib-checksums.sh "$mode"
    done
done
```

The 40 buffer cases compare `crc32_z` and `adler32_z` with direct,
split and incremental inputs. They also check `crc32`, `adler32` and
the full input region after the calls. Lengths 47 and 87 exercise all
eight byte alignments at the start of the braided CRC loop. Null input
is checked separately from an empty buffer.

Each split must recombine to the checksum of the complete buffer.
Another 41 records double the logical length of a zero-filled block,
using suffix lengths from one byte through 2^40 bytes. These cases
exercise wide lengths without reading or allocating such a buffer.
The 81 records compare `crc32_combine`, `crc32_combine_gen`,
`crc32_combine_op`, `adler32_combine` and the three 64-bit offset
variants against the corresponding native calls.

## Compiler settings

All three drivers accept ZLIB_OPT to change the Clang level for
both the original C oracle and the input bitcode. To replay each
level with both interpreter configurations, run

```bash
for level in 0 1 2 3 s z; do
    ZLIB_OPT="$level" bash scripts/compat-zlib-inflate.sh --interpret
    ZLIB_OPT="$level" bash scripts/compat-zlib-roundtrip.sh --interpret
done
```

For the round-trip module, Clang 19 produced 101, 76, 77, 75, 86 and 88 functions respectively.
The unoptimized module uses nested constant pointers to select the
length field of a static code and indices into a table of error strings.
The default level passed all 144 comparisons per configuration on
Linux x86-64 with Ohm 1.100.0-18, in both interpreter configurations
and both standalone Rust configurations.

In an extended Clang 19 run, the strict decoder including its streaming
driver had 50, 41, 41, 40, 45 and 47 functions in the order above.
All six levels passed in both interpreter configurations. Together
with the two standalone Rust configurations at -O2, this checks
1,092 uncompress2 records and 252 streaming records. All 544 entries
of the fixed tables matched in each run.

The round-trip driver passed in both interpreter configurations at all
six levels and in both generated configurations at -O2. This checks
1,008 compression records and 1,008 expansion records with the
explicit allocation policy. Totals count repeated inputs across
configurations. The runs used development builds across multiple
revisions, so they are not a single-revision release attestation.

## Upstream freestanding example

Run `bash scripts/compat-zlib-example.sh` for zlib 1.3.1's
`test/example.c` in its upstream `Z_SOLO` configuration. This runs the
small-buffer stream, large stream with parameter changes, flush and sync
recovery, and preset dictionary tests. This configuration excludes
file-based gzip and the convenience wrappers. The native build runs the
original example. The guest includes the same file with output suppressed
and failure exits converted to traps. Successful guest execution must
return zero. There is no patch to LLVM IR. The linked module is closed
around main by LLVM internalization and global dead-code elimination.

Both builds use Clang's `-ftrivial-auto-var-init=zero`. With Clang 19
at -O2 on x86-64 Linux, removing that flag from the client reproduces
an uninitialized read in the interpreter. In `test_dict_deflate`, the
stream gets its allocator fields before initialization, but the client
sets `avail_in` and `next_in` only after installing the dictionary.
In `deflate.c`, `deflateSetDictionary` saves both fields before using
the dictionary and restores them afterwards. The first failing load is
four bytes at stream offset eight, the saved `avail_in`. Heap
initialization alone cannot fix this stack read. The guest retains its
normal initialization checks. The result applies to the stated build
configuration only.
