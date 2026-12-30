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
