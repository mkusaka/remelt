# LZ4 compression and decompression

Run `bash scripts/compat-lz4-roundtrip.sh` with Clang 19, LLVM 19, mold and Rust on
x86-64 Linux. Use Ohm locally and official Cargo in CI. To avoid a download,
set `LZ4_DIR` to a directory containing the original `lz4.c` and `lz4.h`.
The script checks SHA-256 digests for the same [LZ4 v1.10.0 sources](lz4.md)
in either mode. All outputs stay in a temporary directory.

The native oracle compiles the complete C file at -O2. It compresses each
input with `LZ4_compress_default`, decompresses with `LZ4_decompress_safe` and
checks the length and bytes before writing the fixture. The translated
build uses -Os with `-fno-vectorize -fno-slp-vectorize`. Set `LZ4_VECTORIZE=1` to
use Clang’s ordinary -Os vectorization settings. The guest calls take byte offsets
for the source, compressed and decoded regions. Remelt checks and emits
the complete Clang module without appending any IR. The earlier measurements
below used two extra IR adapters.

By default, the script then runs LLVM `opt` with `internalize,globaldce`
to retain the two public entry points and their transitive dependencies.
Set `LLVM_OPT=opt-19` for a versioned executable name. Pass `--whole` to compile
the original emission instead. The script compiles the selected Rust
source with warnings denied and runs it through
`run_with_region` with a separate fuel budget for each call.

The fixture combines 19 lengths from zero to 4,096 bytes with constant,
periodic and deterministic pseudorandom data. The checks compare exact
compressed lengths and bytes, verify the source was preserved, and compare
decoded lengths and bytes against the input. This exercises two entry points
and their dependencies. Streaming, dictionaries, malformed blocks, larger
inputs and other target layouts require separate tests.

## Local result

On Linux x86-64 with Clang and LLVM 19.1.7, Ohm 1.100.0-18 and mold
2.37.1, all 57 round trips matched in the compiled five-function version.
A separate interpreter run on the full module matched the same 57 cases.
The first attempt to compile the complete module as a single dispatcher
was killed with exit status 137. After splitting dispatch into groups of
32 basic blocks, all 56 functions compiled and the same 57 cases passed
in generated Rust. The full Rust input including the test driver measured
954,955 bytes. The measured source and fixture were byte-identical to the
ones assembled for `--whole`.

The full Rust compilation took 157.04 seconds on a busy host and reported
568,256 KiB peak RSS via Python's `resource.getrusage(RUSAGE_CHILDREN)`
around the rustc command. This single observation excludes C compilation,
translation and execution. It does not set a performance threshold.
The timings above use the scalar Clang configuration. For a separate
whole-module check with [fixed vectors](vectors.md), run
`LZ4_VECTORIZE=1 bash scripts/compat-lz4-roundtrip.sh --whole`.
A successful round trip does not imply the compressor called every function
containing vector instructions.

## Default vectorization

The additional Clang 19 -Os run kept both loop and SLP vectorization
enabled. The full generated Rust module passed all 57 native comparisons.
A separate call into the extracted dictionary renormalization helper
checked 4,096 lanes and the resulting offset. This adds direct execution
evidence for the saturating vector operation. Both checks used the saved
LLVM and native answers from the same input revision. No result for a
different ISA, scalable vectors or the complete upstream test suite is
implied.

## Whole modules at other optimization levels

The command below keeps Clang vectorization defaults. The front end reads
the module, emits the complete source and runs all 57 round trips before
and after Remelt optimization via the interpreter. This mode avoids compiling
the large generated Rust translation unit. For compiled comparisons use
`--whole`. Set `LZ4_DIR` to the directory containing the two verified
upstream files for offline checks.

```sh
for level in 0 1 2 3 s z; do
    LZ4_VECTORIZE=1 LZ4_OPT="$level" bash scripts/compat-lz4-roundtrip.sh --interpret
done
```

At -O0 a single function needs 2,340 blocks. The previous 1,024 block
budget and 65,536 total body-line budget both stopped the decoder. The
updated limits retain 65,536 lines per function and allow 131,072 across
the module, with 4,096 blocks per function. Iterative dominance analysis
does not grow the native stack with graph depth. Regression tests run
a 4,096-block chain with exact and insufficient fuel, accept sixteen
such functions at the module boundary and reject one more body line.
The scalar fast path retains its own narrower eligibility limits.

## Direct calls on unchanged Clang modules

With Clang 19.1.7, the vectorization defaults and the direct region API,
all six optimization levels matched 57 native round trips both before and
after Remelt optimization (684 comparisons). The modules contained 69,
53, 53, 52, 54 and 55 functions respectively. The -Os whole-module Rust
binary also matched all 57 cases. The native compressed lengths and bytes
are checked before decompression, so mutually cancelling errors in the
encoder and decoder would still fail the test.

## Decoder capacity boundaries

Each run also compares 57 exact-capacity calls and 54 calls with one byte
too little space. The native oracle records the signed error returned by
the pinned implementation for each short destination. This exact code
is a differential check for this revision, not a portable LZ4 guarantee.
No assumption is made about bytes inside a failed destination. The driver
checks that the source and the prefix stay unchanged, that the suffix
retains its sentinel, and that a successful decode reproduces the input.
The zero-length cases use a non-null destination with zero capacity.
