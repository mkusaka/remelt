# Upstream record returns and search callbacks

[Run the comparison](../scripts/compat-records.sh) on x86-64 Linux with
Clang and llvm-link from the same installation, mold, GNU binutils,
Python 3 and Rust 2024. The default runs Clang O0 and O2 sequentially.
Pass a single level to reduce compilation time.

```sh
bash scripts/compat-records.sh
bash scripts/compat-records.sh 2
```

The script uses musl [div](https://github.com/ifduyue/musl/blob/0784374d561435f7c787a555aeab8ede699ed298/src/stdlib/div.c),
[ldiv](https://github.com/ifduyue/musl/blob/0784374d561435f7c787a555aeab8ede699ed298/src/stdlib/ldiv.c),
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

- A single downstream C object directly calls `div`, `ldiv`, `lldiv` and an
  ordering function. The script checks its unresolved symbols, then
  relinks it with native objects and the generated archive using
  [object bindings](c-bindings.md#relinking-an-existing-object). Clang
  returns the two 32-bit fields of `div_t` in one register and each
  64-bit pair in two registers. The client checks both fields against
  C division and remainder on 155 defined pairs per integer width,
  including positive and negative extremes. It skips division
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
Results with a `_rust` suffix call the generated Rust library's ordinary
`run_with_buffer` through a safe, stateless Rust function returning a
C-layout pair. The linker gives this function the same name as the
original C function so the benchmark can reuse the exact client object.
The other translated cases call the generated C bindings.
The script checks a checksum against native execution, alternates
measurement order over seven samples and reports median process CPU
nanoseconds per call. A separate executable counts linker-visible
malloc, calloc and realloc calls after checking the malloc hook with a
known allocation. Allocation counting is outside the
timed executable. The benchmark has no environment-independent speed
threshold.

For a one-block register pair with a scalar prefix and two canonical
result stores, an exact writable span at offset zero can use scalar
execution. The generated specialization keeps the input, globals,
block and output fuel charges. It publishes both fields after all
checks pass and leaves padding unchanged. Other span shapes and
functions requiring guest memory use the ordinary machine. The
checked interface and its wire format are unchanged.

The ordinary Rust API can use the same specialization for a buffer in
position zero with exactly the expected length and scalar count. Its
successful path uses a fixed array of at most 64 registers and writes
directly into the borrowed slice. Error strings can allocate. C staging
uses an inline array for lengths zero through sixteen with a fresh
logical length and zeroed contents on every allocation. Longer requests
still reserve heap storage. Neither the counter nor the inline storage
establishes zero allocation across other functions, runtime startup or
dynamically linked libraries.

## Local measurements

These x86-64 Linux runs used Clang 19.1.7 at O2 with builtins, inlining,
loop and SLP vectorization disabled for the input C units. The C client
used O2 and disabled builtins. Remelt used `--opt` and generated Rust
was compiled with Ohm 1.100.0-18 at `-O` and linked with mold 2.37.1.
Each executable had a warmup and produced checksum
`12410368679114234577`. CPU times varied substantially on the shared host.
Compare rows within one run only.

| Run | Path | Median CPU ns/call | Sample range | Observed allocations/call |
| --- | --- | ---: | ---: | ---: |
| 1 | Native musl | 5.25 | 2.32–20.93 | 0 |
| 1 | C, general machine | 605.16 | 456.63–2888.69 | 7 |
| 1 | C, scalar pair with heap staging | 215.92 | 104.16–1402.98 | 1 |
| 2 | Native musl | 2.75 | 2.32–10.71 | 0 |
| 2 | C, scalar pair with heap staging | 142.37 | 91.81–263.67 | 1 |
| 2 | C, scalar pair with inline staging | 101.07 | 84.02–129.59 | 0 |
| 2 | Rust, general machine | 259.42 | 200.59–364.26 | 5 |
| 2 | Rust, scalar pair | 25.29 | 20.01–52.40 | 0 |
| 3 | Native musl | 2.70 | 2.38–2.92 | 0 |
| 3 | C, general machine | 450.14 | 380.41–2049.60 | 7 |
| 3 | C, scalar pair with inline staging | 231.35 | 75.25–342.93 | 0 |
| 3 | Rust, general machine | 312.62 | 271.53–527.46 | 5 |
| 3 | Rust, scalar pair | 72.31 | 20.58–150.50 | 0 |

The first run disabled and enabled the C scalar pair path on the same
translator snapshot. Generated source grew from 63,404 to 65,148 bytes
and archive size from 9,012,256 to 9,016,790 bytes. The respective
single translation times were 115.83 and 12.24 CPU ms. Archive builds
used 10,561.74 and 6,700.36 CPU ms. These isolated measurements do not
establish a build speedup. The second run compared the earlier C
specialization with the later inline and Rust changes. The third
compared the original general machine with the later changes and
recorded exact allocation totals. Over all 150,000 calls the controls
made 1,050,000 C and 750,000 Rust allocation calls. Both specialized
cases recorded zero.

## Symbolic checks for shortened record calls

The [span checker](../proofs/pair_span.py) emits the
[record fixture](../tests/record_abi.rs) and reads both specialized
functions and machine blocks. One function divides two signed words.
The other returns an i32 and a double with four interior padding bytes.
For these two outputs Z3 checks the descriptor guard, staged fuel
charges, trap priority and all sixteen output bytes. Initial bytes,
fuel, token, extent and span size are arbitrary. The checker requires
the same masked operands and scalar operations in both paths and models
the scalar results and possible division failure as shared arbitrary
values. It also checks that a third function with a global load does
not receive the specialization.

The checker also compares the emitted Rust and C scalar bodies and
verifies the Rust position, length, arity and base token for each
function. Eight deliberately changed emissions must produce
counterexamples. They alter the initial fuel, output fuel, source
register, padding write, extent guard, Rust position, arity and token. The argument assumes normal allocation within the checked
limits, valid handles, the stated runtime charge and memory semantics and
correct Rust compilation. It does not prove arithmetic helper semantics,
the Python extractor or all possible record layouts.
