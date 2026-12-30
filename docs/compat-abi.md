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
[C interface](c-abi.md) preserves that order. The application calls
`remelt_buffer_call_adler32_z(fuel, seed, handle, length)` directly.
Clang compiles unmodified upstream `adler32.c` to LLVM IR without an
adapter or a rewrite pass. A separate native build of the same file
provides the comparison object. Both implementations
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
binary-compatible replacement for zlib. The caller explicitly stages
each slice and replaces its pointer with a handle.
The generated archive uses the downstream toolchain. Provenance of the
translator archive does not attest that later build.

## Earlier adapter-based experiment

An earlier test inserted a small C wrapper to move the pointer to the
first position. The CLI extracted from the [unsigned 0.2.0 development archive](consumer-check.md#local-020-development-snapshot)
with SHA-256 `dc4427d7f480ff99d59fc23baa10556831c28d06071ce4a22360ad7774e8dabf`
passed 42 cases at each of `-O0` and `-O2` on Linux x86-64. The application
used Clang 19.1.7, Ohm 1.100.0-18 and mold 2.37.1. Appending a newline to
an isolated copy of `zlib.h` caused the source digest check to reject the
input before compilation. These results apply to that local snapshot.

## Direct call evidence

The subsequent Linux x86-64 run used the local Ohm 1.100.0-18 CLI build,
Clang 19.1.7 and mold 2.37.1 with the unmodified upstream file. It passed
42 cases at each of `-O0` and `-O2` using the original seed, buffer and
length order. An early implementation shifted the prefix in the wrong
direction. The native checksum comparison and a separate last-position
write test both detected this before acceptance. The corrected placement
copies each preceding scalar left by one slot and writes the saved
allocation token at the specified index.

[The buffer proof](../scripts/prove-buffer.sh) checks the actual placement
helper for five arbitrary u64 slots and any host index. It verifies every
scalar's location and the pointer value, plus rejection without mutation
for out-of-range positions. The isolated harness uncovered zero failures in 86 checks with one
unreachable. [Regression tests](../tests/abi.rs) cover leading, middle
and trailing pointers, multiple-pointer rejection and both register-only
backends. Ordinary leading-buffer calls use a compile-time position of
zero and skip the rearrangement.

## Buffer argument storage

The interpreter and ordinary machine backend keep the guest buffer
token and up to fifteen scalar arguments on the stack. Longer lists
use a vector. This saves the argument allocation only. Guest memory
and frames can still allocate. Register-only control flow has at most
128 argument registers, so its buffer adapter uses 128 inline slots.
Oversize lists still reach the existing argument and name checks
after the input fuel charge.

The [Kani harness](../scripts/prove-buffer.sh) checks one arbitrary
base and three scalar words with both four inline slots and three
slots plus heap storage. It checks order, length and return forwarding.
[Machine tests](../tests/buffer.rs) also pass 15, 16 and 128 scalars
through both engines and verify a guest write and the final scalar.

A local x86-64 Linux test used the same compiler versions, timing loop,
allocation hooks and inputs as the [record measurements](compat-records.md).
A synthetic LLVM function took a numerator, an unused pointer and a
denominator. It branched on a zero denominator, returning zero there
and otherwise returning the wrapping sum of signed quotient and
remainder. A Rust wrapper called `run_with_buffer_at::<1>` with a
one-byte slice and 10,000 fuel, returning this sum in the first
field and zero in the second. The checksum remained
`12410368679114234577`. Over 150,000 calls the linker hooks recorded
150,000 allocations before the change and zero afterwards. Seven
alternating samples gave median process CPU times of 74.91 and
68.00 ns per call respectively. The ranges of 28.46–274.78 and
36.07–208.58 ns overlap substantially.
