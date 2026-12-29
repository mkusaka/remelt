# Read-only region calls

The [emitter](../src/dag.rs) already identifies functions which can
only read a single initialized allocation. The legacy buffer API passed
a fixed virtual address to those functions. Region calls used to create
a machine, stage a second copy and dispatch every block even when the
function already had an immutable implementation.

For [eligible functions](compat-search.md#read-only-fast-path) the
[region adapter](../src/borrowed.rs) now resolves all arguments in
signature order. It passes the actual first word separately from the
remaining words. This preserves an arbitrary 64-bit scalar, a null
pointer and an interior pointer with its allocation tag. Slicing the
buffer at the first offset would lose access to earlier bytes, including
those reachable through a second pointer or a negative GEP.

Input fuel and the memory cap are checked before resolving offsets.
Every load validates its tag and range. Checked pointer returns must be
null or in the allocation, including one-past, before the output charge.
There is no write to undo. A function which could store still uses
transactional staging and commits only after all checks. The
[region tests](../tests/region.rs) cover both paths in the same module.
The [generated Kani harness](../scripts/prove-generated.sh) checks an
i16 load on arbitrary three-byte contents, two independent u64 words
and any u64 budget. It checks scalar and pointer results separately.

## Reproduction

Run `bash scripts/compat-regions.sh --bench` on Linux x86-64 using
the [C ABI prerequisites and source pins](c-abi.md#pointer-arguments-and-results-in-one-byte-region).
Both Clang levels run the normal differential suite before the timed
`-O2` archive is used. The original musl functions compile separately
with `-O2 -fno-builtin` and renamed native symbols. The generated archive
uses the same three sources, `--opt` and the package's default checked
exports. The local measurements used Clang 19.1.7, Ohm 1.100.0-18 and mold.

The [driver](../scripts/bench-region.c) uses one live handle per size.
Each of three processes discards one warm-up and measures seven rounds
with rotating mode order. Results are medians of 21 thread CPU time
samples in nanoseconds per call. Each checked call receives 1,000,000
fuel units. Equal nonzero ranges start at offsets zero and n, swapping
order on each comparison. The two `memmove` cases copy n bytes from
offset zero to offset n or one. Disjoint native moves may delegate to
the system memcpy. Calls reuse the same bytes within a sample. The
driver checks statuses, accumulated return values and the entire final
region, including bytes outside the active ranges.

For n = 64 each sample contains 200,000 native or 2,048 guest calls.
For n = 1,024 those counts are 20,000 and 128. A separate sample performs
`floor(100000 / region_bytes) + 64` round trips through the C
`copy_in` and `copy_out` helpers. Guest timings exclude these host
transfers and include all internal staging.

## Measurements

The previous checked archive and the new archive ran separately on a
shared host. Each native column reports the reference from the same
processes as the adjacent checked column. Differing native measurements
illustrate the noise between runs.

| n | Region bytes | Function | Native before | Checked before | Native after | View after |
| ---: | ---: | --- | ---: | ---: | ---: | ---: |
| 64 | 128 | memcmp | 72.91 | 8,055.48 | 42.30 | 144.03 |
| 64 | 128 | strncmp | 167.94 | 7,110.80 | 89.29 | 207.08 |
| 64 | 4,096 | memcmp | 87.47 | 23,780.43 | 49.21 | 145.34 |
| 64 | 4,096 | strncmp | 156.01 | 25,427.15 | 63.93 | 207.25 |
| 1,024 | 2,048 | memcmp | 804.68 | 141,649.20 | 594.55 | 1,826.15 |
| 1,024 | 2,048 | strncmp | 2,704.48 | 75,930.30 | 861.72 | 2,569.12 |

The clearest result is the cost of reading 64 bytes as the region
grows. The two view medians changed by less than 2 ns across the two
region sizes. Both still include per-instruction checks and are slower
than the native objects. Do not use these ratios as thresholds.

| n | Region bytes | Native disjoint | Checked disjoint | Native overlap | Checked overlap | Host in + out |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 64 | 128 | 5.98 | 835.47 | 11.16 | 2,658.31 | 370.87 |
| 64 | 4,096 | 5.74 | 10,058.15 | 9.90 | 16,413.07 | 12,656.30 |
| 1,024 | 2,048 | 15.80 | 4,323.84 | 80.62 | 34,063.85 | 5,978.34 |

These write and transfer measurements are from the new archive. Writes
still pay for staging the full allocation. Use a handle sized to cover
the required range and reuse it across calls where possible. A future
write optimization must keep all aliased reads coherent and preserve
the original bytes on a failed result check or final fuel charge.
