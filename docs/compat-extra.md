# musl byte comparison experiment

Run `bash scripts/compat-extra.sh` on Linux with Clang, mold, rustc, the Cargo
frontend, curl and sha256sum. For an offline run, set `MUSL_MEMCMP_SOURCE`
to a copy of the [pinned upstream file](https://github.com/ifduyue/musl/blob/0784374d561435f7c787a555aeab8ede699ed298/src/string/memcmp.c).
The script checks the same SHA-256 digest on either path. No upstream source
is stored in this repository.

The harness includes the unchanged source and calls it on two adjacent byte
ranges of equal length. It disables compiler builtin substitution with
`-fno-builtin`. Native Clang -O2 provides expected signed results. Each
generated module runs through `run_with_buffer` with a 20,000-unit fuel
budget. Every call checks both the exact return value and the entire buffer,
which must remain unchanged. Exact values match this implementation, while
the C standard only requires the sign of a nonzero comparison.

- All 65,536 ordered pairs of individual bytes test unsigned ordering.
- Lengths 0 through 64 add 65 equal pairs. For each nonempty length, the
  harness places a single mismatch at every position, in both directions.
  Those 4,160 cases include first-byte exits and full-length scans.

## Local measurements

On x86-64 Linux with Clang 19, Ohm and mold, all 837,132 comparisons passed.
Each row covers 69,761 calls in each mode. The script compiles all 12 modules
with rustc -O. Source lengths include the generated runtime and were identical
across Remelt modes for each Clang level.

| Clang | Rust bytes per module | Default (ms) | Remelt `--opt` (ms) |
| --- | ---: | ---: | ---: |
| -O0 | 13,498 | 119.467 | 83.425 |
| -O1 | 13,490 | 14.721 | 14.792 |
| -O2 | 13,490 | 16.366 | 13.603 |
| -O3 | 13,490 | 13.684 | 12.998 |
| -Os | 13,490 | 26.134 | 26.181 |
| -Oz | 12,396 | 47.746 | 65.923 |

Times cover a single pass through the cases, including buffer reset, runtime
setup and result checking. Parsing, compilation and fixture preparation are
outside the timer. Scheduling and run order affect these values. They show
test cost only. No speedup or native throughput ratio follows from this run.
The experiment covers an individual musl routine and this wrapper, with no
claim of general libc, ABI or cross-platform compatibility.
