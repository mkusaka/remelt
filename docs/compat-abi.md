# Consuming translated zlib from C

The [C consumer check](../scripts/compat-abi.sh) compiles the complete
[Adler-32 implementation](https://github.com/madler/zlib/blob/51b7f2abdade71cd9bb0e7a373ef2610ec6f9daf/adler32.c)
from zlib 1.3.1. It reads the revision and five SHA-256 digests from
[the existing zlib comparison](../scripts/compat-zlib.sh) and verifies
the source files before use. It requires x86-64 Linux, Clang 19, Rust
2024, GNU binutils, mold and Python 3. Set `ZLIB_DIR` to a directory
containing those five files to run without network access.

## Replay

Use a trusted CLI extracted from a [verified candidate](release.md).
Run from the checkout containing the test script.

```sh
REMELT=./remelt/remelt bash scripts/compat-abi.sh
```

Without `REMELT`, the script builds the local CLI offline through the
active Cargo frontend. Use Ohm locally. The default Clang levels are
`-O0` and `-O2`. Pass levels explicitly to select another subset, for
example `bash scripts/compat-abi.sh 2 s`. Remelt uses `--opt` in each case.

## What the application tests

The zlib update signature places the seed before its pointer. The
[current C ABI](c-abi.md) accepts one leading pointer. A small C adapter
takes the buffer first and supplies a byte offset, length and seed. It
includes upstream `adler32.c` unchanged. Clang emits one module that
goes directly into Remelt without rewriting LLVM IR. The test separately
compiles unmodified `adler32.c` into a native object. Both implementations
link into one C11 process, using prefixed symbols for the translated code.
The application includes only the public C headers. No Rust consumer or
Remelt source tree is linked into it.

Each Clang level covers 42 cases across three input patterns and fourteen
lengths. The cases include the empty prefix, eight-byte transfer boundaries,
the sixteen-byte processing loop and the 5,552-byte reduction interval.
Every result must agree with native `adler32_z` and a separate byte-at-a-time
recurrence. The first third of each prefix seeds a second call over the
remainder. The application also checks native `adler32_combine` and its
translated checked, session and direct exports against the same result.
It transfers the entire 11,105-byte input through the generated copy
helpers, verifies that it remains unchanged and retries after fuel and
out-of-range traps.

## Limits

This is an integration test of one checksum translation unit. It does
not cover compression, streaming structures, host pointer layouts or a
binary-compatible replacement for zlib. The C adapter is required for
the pointer position. The scalar combine operation needs no adapter.
The generated archive uses the downstream toolchain. Provenance of the
translator archive does not attest that later build.

## Local evidence

The CLI extracted from the [unsigned 0.2.0 development archive](consumer-check.md#local-020-development-snapshot)
with SHA-256 `dc4427d7f480ff99d59fc23baa10556831c28d06071ce4a22360ad7774e8dabf`
passed 42 cases at each of `-O0` and `-O2` on Linux x86-64. The application
used Clang 19.1.7, Ohm 1.100.0-18 and mold 2.37.1. Appending a newline to
an isolated copy of `zlib.h` caused the source digest check to reject the
input before compilation. These results apply to that local snapshot.
