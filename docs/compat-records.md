# Upstream record returns and search callbacks

[Run the comparison](../scripts/compat-records.sh) on x86-64 Linux with
Clang and llvm-link from the same installation, mold, GNU binutils,
Python 3 and Rust 2024. The default runs Clang O0 and O2 sequentially.
Pass a single level to reduce compilation time.

```sh
bash scripts/compat-records.sh
bash scripts/compat-records.sh 2
```

The script uses musl [ldiv](https://github.com/ifduyue/musl/blob/0784374d561435f7c787a555aeab8ede699ed298/src/stdlib/ldiv.c),
[lldiv](https://github.com/ifduyue/musl/blob/0784374d561435f7c787a555aeab8ede699ed298/src/stdlib/lldiv.c)
and [bsearch](https://github.com/ifduyue/musl/blob/0784374d561435f7c787a555aeab8ede699ed298/src/stdlib/bsearch.c),
plus the Emscripten [search client](https://github.com/emscripten-core/emscripten/blob/ab283022f41d6c179f21bd97e3e520fbc09004e1/test/core/test_bsearch.c)
and [expected output](https://github.com/emscripten-core/emscripten/blob/ab283022f41d6c179f21bd97e3e520fbc09004e1/test/core/test_bsearch.out).
Set `MUSL_ROOT` and `EMSCRIPTEN_ROOT` to use local checkouts.
Local copies and downloads must match all pinned SHA-256 digests.
An existing trusted Remelt executable can be selected with `REMELT`.
The script uses temporary storage and compiles each C input separately.
Neither the upstream sources nor their LLVM instructions are edited.

## Comparisons

- A single downstream C object directly calls `ldiv`, `lldiv` and an
  ordering function. The script checks its unresolved symbols, then
  relinks it with native objects and the generated archive using
  [object bindings](c-bindings.md#relinking-an-existing-object). Both
  functions return two signed integer fields in registers. The client
  checks both fields against C division and remainder on 155 defined
  pairs, including positive and negative extremes. It skips division
  by zero and the overflowing signed division.
- For 72 seeds, the ordering function fills zero through seventeen
  quotient and remainder records, sorts them with a two-field comparator
  and searches for a present or absent key. The native system sort and
  the [guest sort](libc.md#guest-comparison-callbacks) may order equal
  records differently. The client compares a checksum of the sorted
  numeric fields and a hit bit. Both paths use musl binary search.
- The original Emscripten program calls its own comparator and prints
  six hits and four misses. Native execution with musl must match the
  upstream text with a final newline. A separate guest observation
  unit handles only the two print formats used by this program. It
  checks the number of calls and records their values without doing
  host I/O. The interpreter runs with the built-in binary search. The
  generated archive runs with musl binary search. Both must reproduce
  the ten expected results.

This exercises a Linux LP64 build of a portable test. An Emscripten
or WebAssembly target is outside this check. The print observer is specific to this fixture.
The script disables inlining, builtins and vectorization to retain the
library boundaries. It does not provide a general variadic output API,
host callbacks or full libc compatibility.

## Measuring record calls

Run `bash scripts/compat-records.sh --bench` for an optional O2
measurement using the pinned inputs above. Set `REMELT_BASELINE` to
compare a second translator executable on the same host. This uses
musl division, binary search and the ordering probe in one module.
Only `ldiv` runs during the timed loop. The script reports CPU and
wall time for translation, binding generation, archive construction
and client linking. Those individual build measurements include process
startup and can be sensitive to system load.

The client calls the original prototype 150,000 times per sample.
The script checks a checksum against native execution, alternates
measurement order over seven samples and reports median process CPU
nanoseconds per call. A separate executable counts linker-visible
malloc, calloc and realloc calls. Allocation counting is outside the
timed executable. The benchmark has no environment-independent speed
threshold.

For a one-block register pair with a scalar prefix and two canonical
result stores, an exact writable span at offset zero can use scalar
execution. The generated specialization keeps the input, globals,
block and output fuel charges. It publishes both fields after all
checks pass and leaves padding unchanged. Other span shapes and
functions requiring guest memory use the ordinary machine. The
checked interface and its wire format are unchanged.
