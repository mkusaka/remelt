# Extracted LZ4 sizing functions

Run `bash scripts/compat-lz4.sh` on Linux with Clang and llvm-extract from
the same LLVM release, mold, GNU coreutils and a Rust toolchain. Set
`CLANG` and `LLVM_EXTRACT` for versioned executable names. The script uses
the Cargo frontend on PATH and a locked, offline Remelt build.

The two source files are [LZ4 v1.10.0](https://github.com/lz4/lz4/tree/ebb370ca83af193212df4dcbadcc5d87bc0de2f0/lib)
at revision `ebb370ca83af193212df4dcbadcc5d87bc0de2f0`. Set `LZ4_DIR`
to a directory containing the unmodified `lz4.c` and `lz4.h` files to use
them offline. Otherwise the script fetches those two files with curl. Both
paths check SHA-256 digests before compilation. All fixtures and binaries
are temporary.

## What the test exercises

The native oracle links the full upstream C translation unit at -O2 with a
separate driver. For each Clang level from -O0, -O1, -O2, -O3, -Os and -Oz,
the script emits LLVM assembly for the same source and runs llvm-extract to
select two public definitions.

- `LZ4_compressBound` computes the compression output capacity, including
  an integer division and a check against the maximum supported input.
- `LZ4_decoderRingBufferSize` rejects invalid block sizes and clamps small
  valid block sizes to a minimum before calculating the capacity.

For each extracted module, Remelt emits both default and optimized Rust.
The test compiles the resulting 12 modules with warnings denied and unsafe
code forbidden. It passes the signed input's 32-bit representation to the
public `run` entry point and compares the complete returned integer to the
native result.

Each function receives 70,179 test inputs per configuration. The count
includes repetitions across the following groups.

| Input group | Calls per function |
| --- | ---: |
| Every integer from -32 through 65,535 | 65,568 |
| Maximum input size plus each offset from -256 through 256 | 513 |
| Deterministic multiplicative sequence masked to nonnegative values | 4,096 |
| Signed integer minimum and maximum | 2 |

## Local result

On Linux x86-64 with Clang and llvm-extract 19.1.7, Ohm 1.100.0-18,
and mold 2.37.1, all 12 configurations matched. This is 140,358 calls per
configuration and 1,684,296 successful comparisons across the matrix.

## Scope

Extraction removes unrelated definitions before translation. A successful
run covers the two scalar sizing routines and the tested Clang lowering
patterns. Neither compression nor decompression runs in generated Rust.
The experiment does not check binary compatibility, arbitrary input buffers
or whole-library translation. See the separate [whole-module checks](library-gaps.md).
