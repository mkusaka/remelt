# UTF-8 validation, repair and conversion

[The differential test](../scripts/compat-utfcpp.sh) uses the unmodified
[utfcpp v4.0.6](https://github.com/nemtrif/utfcpp/tree/v4.0.6) C++ headers.
On x86-64 Linux it requires Clang++ 19, mold, Python 3, Cargo and rustc.
The script verifies the archive SHA-256 before extracting the headers.
Set `UTFCPP_ARCHIVE` to a local release archive for offline use.

```sh
scripts/compat-utfcpp.sh --all
```

Clang compiles a C++17 client twice with the same options, once for native
execution and once to textual LLVM IR. The test feeds that IR directly to
Remelt. `CLANGXX` selects the compiler and `UTFCPP_OPT` selects the Clang
optimization level, defaulting to `2`. The `--all` flag compares the
interpreter and generated Rust, each before and after Remelt optimization.

The client checks UTF-8 validity, finds the first invalid sequence,
identifies an initial byte order mark and replaces malformed sequences
with U+FFFD. Only repaired UTF-8 goes into the unchecked UTF-16 and UTF-32
converters. Each conversion also runs in reverse. Explicit input lengths
preserve embedded zero bytes. The 24-byte input limit leaves room for 72
repaired bytes, 24 UTF-16 units and 24 UTF-32 units. Each non-BMP scalar
needs four input bytes for two UTF-16 units.

The 1,024 distinct inputs cover every single byte, every possible lead
byte before continuation bytes, scalar boundaries, surrogates, truncated
and overlong sequences, deterministic valid text and arbitrary byte
strings. The comparison checks the native return bits and all 384 buffer
bytes. Independent Rust checks cover the first error position, BOM,
valid input preservation, validity of the repair, both encodings,
both round trips and every untouched byte. Malformed sequence grouping
follows utfcpp's replacement policy.

The test uses pointer iterators and fixed local arrays. It excludes
standard library containers, exception-throwing iterators and file I/O
inside the guest.

## Guarded local constant

At optimized Clang levels the test runs both the explicit U+FFFD overload
and the default overload. The latter initializes a function-local static.
The test checks that guard calls survive in the IR and that both native
builds agree byte for byte. At `-O0` it runs the explicit overload only.
The default overload then contains a potentially throwing initializer
and an abort path outside this subset.

The frontend accepts one closed x86-64 Linux Itanium initializer for a
32-bit literal. The guard and object must have paired names, zero initial
values, exact alignment and no escaping references. The recognized control
flow has no extra predecessors, callbacks, reentry or exception edges.
The first guard byte is read with acquire ordering. On the slow path it
must be zero, so acquisition succeeds in the single guest thread.
After the literal store, a release store publishes the first byte.
Later calls in the same guest skip initialization. Separate invocations
have separate memory images. No host synchronization is provided.

[The Z3 model](../proofs/local_static.py) checks the guard comparisons,
branch directions and publication value for one step from an uninitialized
or already published state. It assumes the validated region and successful
guest memory operations. Six mutations check that the model detects
inverted guards, inverted branches, failed acquisition and failed publication.
