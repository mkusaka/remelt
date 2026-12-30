# Binary search and string spans

`bash scripts/compat-search.sh` checks two more musl functions from
revision `0784374d561435f7c787a555aeab8ede699ed298`.
The [harness](../scripts/compat-search.sh) fetches
[bsearch.c](https://github.com/ifduyue/musl/blob/0784374d561435f7c787a555aeab8ede699ed298/src/stdlib/bsearch.c)
and [strspn.c](https://github.com/ifduyue/musl/blob/0784374d561435f7c787a555aeab8ede699ed298/src/string/strspn.c),
or reads them from a local source tree selected by `MUSL_ROOT`.
Both paths require the same SHA-256 digests. No upstream sources are
checked in.

The Linux driver includes the original C files with a comparator and two
wrappers. Clang uses `-D__NO_INLINE__` to suppress glibc's own inline
definition of bsearch and `-fno-builtin` to preserve library calls.
Keeping the comparator externally visible supplies a compatible local
callback target even if Clang inlines every call from the wrapper.
Making it static initially left optimized modules with an indirect call
inside bsearch and no matching local target. Remelt rejected those modules.

The native driver links the same LLVM input that passes through Remelt.
The translated driver calls `run_with_buffer` with 100,000 fuel units and
checks the full buffer remains unchanged. Every return value must match
both the native output and an independent Rust oracle.

* Binary search uses 12 lengths between zero and 128, with every possible
  byte key and a sorted prefix of the even byte values. The wrapper
  returns the found index or -1, checked by a linear search.
* String spans cover all 255 nonzero starting bytes, ten lengths from
  zero to 63, and four accept sets including an empty set, a singleton
  and a repeated byte. The longer sets exercise bit-set construction and
  a non-member in the middle of the string. Rust counts matching prefix
  bytes by direct membership tests.

The six Clang levels are `-O0`, `-O1`, `-O2`, `-O3`, `-Os` and `-Oz`.
Each default and optimized emission checks 3,072 searches and 10,200
string spans. The full matrix requires 159,264 agreements. Coverage
excludes host callbacks, unsorted input and unterminated byte sequences.

## Read-only fast path

When a module has no globals, a direct buffer call can use the host slice
as an immutable view of guest allocation 1. The emitter considers nonvariadic
functions with at least one argument, one to 64 reachable blocks, at
most 512 registers, at most 128 arguments, at least one load, register
operations, checked GEPs
and ordinary branches or returns. Calls, allocation, writes, memory
intrinsics and other unsupported instructions rule out the view. Dynamic
`run`, persistent instances and internal calls keep their existing paths.
The optimized search wrappers qualify at `-O2`. Unoptimized stack
allocations and the string span's writable bit set retain the full machine.

[The adapter](../src/borrowed.rs) checks the argument limit, input fuel
and guest memory limit before the function checks its arity. For the legacy
buffer API the first argument remains the virtual token `1 << 32`.
`run_with_buffer_at::<POS>` can place this token in any argument slot.
For nonzero positions the view stages only the argument words in a
fixed-size array bounded by the 128-argument eligibility limit. It checks
arity and position after the input charge and memory check. The original
first scalar receives the same width mask as all other scalar arguments.
The generated test compares positions, arity errors, loads and fuel traps
with the full machine. The cross-crate test also checks constant-name
dispatch on a one-byte load. The timings below predate these changes.
[Region calls](region-performance.md) use the same kernels with an
explicit first word. Every load checks that
the pointer names this allocation before validating the offset and width.
A different high word, including a global ID, returns `invalid allocation`.
A valid ID with an invalid range returns `out of bounds`. The default path reads
a checked byte slice, zero-pads it, decodes little endian and masks to
the requested width. This path uses the regular GEP and fuel checks.
On success the adapter charges the output transfer even
though the immutable slice cannot change. Traps leave caller bytes intact.

For a counted self-edge with one or two consecutive read streams, the
emitter can check their spans before entering the loop. The 64-bit counter must
advance by one to a fixed exclusive limit. Each GEP must use an argument
as its base, index by this counter and step by the full load width
(1, 2, 4 or 8 bytes). The other operations must pass the total-operation
check in [the counted-loop emitter](../src/counted.rs). The generated
view checks the allocation tag, slices from the possibly unaligned base,
then takes a nonempty range of complete chunks and charges all iterations.
It decodes each chunk in little-endian order. Peeling the final iteration
preserves both the current PHIs and their next values at the exit. If
the range or fuel check fails, the original per-step path determines
the first trap, including when a GEP overflows before an invalid load.

Two streams can have different element widths and overlapping addresses.
Both must use the same counter, start and exclusive end. Only after
both nonempty ranges have been validated does the view charge the loop.
The ranges then have equal chunk counts, so zipping their prefixes after
peeling the last pair cannot discard a load. This also preserves the
original GEP and load results for subsequent scalar operations.

To measure the public region call, run
`python3 scripts/bench-dot.py BASELINE CANDIDATE` on little-endian Linux
with two Remelt binaries. The driver computes 1,024 dot products of two
16-bit vectors with a data-dependent length up to 8,192. It rotates
process order and compares checksums across 12 seeds. The native driver
uses Clang `-O3`, and both Rust drivers use the same Clang `-O1` IR,
`remelt emit --opt` and `rustc -O`. Process CPU time includes startup.

| Implementation | CPU ms min / median / max |
| --- | ---: |
| Native C | 1.764 / 3.444 / 19.181 |
| Per-load checks | 14.137 / 26.419 / 63.313 |
| Two validated ranges | 2.912 / 3.836 / 8.553 |

This run used Clang 19.1.7, Ohm 1.100.0-18 and mold with affinity to
one logical processor on a shared Linux x86-64 host. The median was
1.11 times native for this workload. The wide ranges preclude a general
timing guarantee.

Unrolled byte reads can share one range check within a block. The first
load must read the base itself. Subsequent loads use the most recent
constant byte offset from that base, from zero through 64. The emitter
stops before any operation that can trap independently. After a valid
first byte, every such GEP fits the signed offset because the allocation
holds at most 16 MiB. The highest byte accessed determines whether the
whole read succeeds. `read_window` proves that bound for sparse and
unordered offsets, including offsets beyond the last load in source order.

For a two-block loop, the emitter can test 16 iterations at a time.
The first block reads one to four byte streams. Its continuation
predicate may use only constants and total operations on those bytes.
The second block advances each pointer by one and decrements a 64-bit
counter. These are the only loop-carried values. The emitter places
the grouped check on the single
external edge into the loop, after assigning its PHIs. The backedge
resumes scalar execution without repeating a failed check on each byte.
Counts below 64 stay scalar. After checking the slices and the budget
for 16 iterations, the view evaluates the first 16 lanes in order,
stopping at the first failing predicate. Later chunks advance only when
all lanes continue. The view deducts fuel only for iterations that can
skip both blocks. The stopping iteration and final iteration run in
the original order, preserving exit PHIs and the charge for early return.
`scan_iteration` proves the bounds on offsets, counters and fuel.
`scan_prefix` proves by induction that a fully continuing prefix leaves
the same pointers, count and fuel as successive scalar iterations. These
proofs assume independent lane predicates and the validated recurrence.

[Verus](../proofs/borrowed.rs) checked nine model functions with
17 verified obligations. The
`stream_range` and `stream_charge` proofs cover address and lane bounds,
the final counter comparison, the charge product and the residual budget
at each prefix. `paired_streams` combines them for arbitrary valid lanes
in both ranges, including aliases, with one charge per iteration.
The first three functions cover the
range-test equivalence, correspondence of initialized bytes and unchanged
copy-back, and accounting of the two transfer charges. The assumptions
include a single initialized allocation, a successful path's instruction
cost, and identical block semantics. The model does not prove eligibility
analysis. The generated Kani harness in
[`scripts/prove-generated.sh`](../scripts/prove-generated.sh) checks an
actual i16 entry on an arbitrary three-byte array, u64 token and u64 budget.
It covers both valid offsets, incorrect IDs, invalid ranges, charge
precedence and agreement of the fixed, dynamic and region entries.
A second emitted function loads through the first word, then returns
an independently chosen pointer. Kani checks that the result belongs
to the input allocation or is null, including when fuel would run out
during the final transfer. [The regression](../tests/generated.rs) compares the view
against the full machine for all five integer memory widths and tests
fallback for a function with a store.

## Timing

`bash scripts/compat-search.sh --bench` first repeats both translation
modes at `-O2`. It then builds a second module adding a batch wrapper and
times successful and unsuccessful searches of 128 bytes with every byte
key. Single mode passes one key per call. Batch mode makes one call per
256 keys. Every Rust executable compiles the same generated source.
One calls the full guest machine explicitly with buffer creation and
copy-back. Two more call the public API using the immutable view,
through either dynamic name lookup or a fixed entry.

Each native sample has 4,096 sweeps and each translated sample has 1,024.
The harness compares normalized checksums against the sum of all positions
minus 128 misses per sweep. It alternates process order and collects nine
elapsed-time samples per configuration. The two clock readings exclude
process startup.

On Linux x86-64 with Clang 19.1.7, Ohm 1.100.0-18 and mold, all 159,264
matrix checks passed. The following cells show median wall nanoseconds
per search and the observed range on a shared host before adding the
fixed entry.

| Mode | Native | Full machine | Immutable view |
| --- | ---: | ---: | ---: |
| Single | 44.95 (17–264) | 3944.85 (2003–11116) | 86.81 (45–183) |
| Batch | 60.40 (26–129) | 2214.19 (605–4681) | 161.44 (65–318) |

The view reduced both medians relative to the full machine. Native and
view ranges overlap. Separate runs varied substantially, and the longer
batch loop adds control flow. The measurements cannot establish a stable
native ratio or an advantage from batching.

For the same six-function benchmark module the extra three direct entries
grew generated source from 37,499 to 43,695 bytes. In three alternating
`rustc --crate-type lib -O` builds the archive grew from 337,154 to
346,856 bytes, maximum RSS rose from 164,224 to 169,956 KiB and median
process CPU time rose from 6.43 to 7.54 seconds. Compile-time ranges
overlapped. A module with no eligible loads at `-O0` produced byte-identical
source to the previous backend.

## Fixed entry experiment

The fixed implementation accepts an immutable byte slice and a fixed-size
argument array. Small bodies expose the argument count and budget to
the optimizer. A four-way recheck gave the following median wall times
in nanoseconds per search. Each row compares the same sequence of keys.

| Mode | Native | Full machine | Dynamic view | Fixed view |
| --- | ---: | ---: | ---: | ---: |
| Single | 31.13 | 2980.93 | 58.94 | 18.33 |
| Batch | 27.80 | 672.19 | 34.03 | 18.90 |

The fixed ranges were 10.90–49.10 ns and 12.21–169.36 ns, respectively.
Those overlap native timings and dynamic views. Repeating after marking
GEP and address packing inline gave single-search medians of 35.28 ns
native, 1940.49 ns full machine, 102.25 ns dynamic view and 73.40 ns
fixed view. Batched medians were 56.76, 1084.35, 123.88 and 59.54 ns
in the same order. The repeat still favors the fixed view over the dynamic
view. The difference from native changes direction between runs.

Variance makes the single
load [structural gate](../tests/zero_copy.rs) a better CI check than a
wall-clock cutoff. The test compiles a consumer crate separately to
exercise cross-crate inlining. With the fixed entries and inline GEP
helpers the benchmark module produced 44,260 bytes of Rust and a
457,316-byte archive. GNU size reported 44,133 bytes of text, compared
with 40,143 for dynamic views alone and 38,017 for the full machine.
The archive includes compiler metadata in addition to machine code.

## Contiguous read benchmark

Run `python3 scripts/bench-borrowed.py BASELINE CANDIDATE` with two
remelt binaries, Clang, rustc and mold. The script compiles the same
unsigned 32-bit reduction directly with Clang 19.1.7 at `-O3` and feeds
both translators identical `-O1` scalar IR. Ohm 1.100.0-18 compiles both
generated programs with `-O`. Each process makes 4,096 calls on 64 KiB,
varying the length with the previous result. The generated calls use
`buffer_0` with a 300,000-unit budget. Six rounds rotate the order.
All three programs returned checksum 1407610891.

| CPU milliseconds per process | Minimum | Median | Maximum |
| --- | ---: | ---: | ---: |
| Clang | 4.576 | 7.887 | 17.528 |
| Per-step checks | 76.837 | 119.897 | 402.503 |
| Checked chunks | 7.054 | 12.517 | 14.984 |

These measurements include startup and initialization on a shared host.
They measure one reduction shape. They do not cover vectorized input IR,
arbitrary memory access patterns or the cost of reading a writable region.

## Unrolled loads in zlib

Run `python3 scripts/bench-adler.py ZLIB_DIR BASELINE CANDIDATE` with
a zlib 1.3.1 source tree. The driver checks the source digest and
compiles the original `adler32.c` with Clang 19.1.7 at `-O3` for native
calls. Both remelt binaries take the entire translation unit as Clang
`-O1` IR with `--opt`. Ohm 1.100.0-18 compiles both outputs at `-O`.
The generated driver calls `run_with_buffer_at::<1>` with a budget of
1,000,000 units per call. Each batch makes 256 calls to `adler32_z`,
varying one byte and feeding the previous result into the seed and length
of the next call on a 64 KiB buffer. The final checksum was 2269221337.

| CPU milliseconds per batch | Minimum | Median | Maximum |
| --- | ---: | ---: | ---: |
| Clang | 6.164 | 12.453 | 20.723 |
| Previous dispatcher | 211.602 | 280.374 | 446.113 |
| Borrowed with checked windows | 10.063 | 14.927 | 29.791 |

Six processes per mode ran in rotating order. Each slower dispatcher
process ran one batch. Native and windowed processes each ran eight,
with CPU time divided by eight. Times include process startup. The
previous 128-register limit had excluded the 254-register function from
the borrowed path. These figures include both the eligibility change
and coalescing byte loads. Variation on the shared host was substantial.
They apply to the checksum routine alone, outside the compression pipeline.

## Early exits in musl

Run `python3 scripts/bench-scan.py MEMCMP_C BASELINE CANDIDATE`
with the pinned musl source from [the region test](../scripts/compat-regions.sh).
Clang 19.1.7 emits one IR file with `-O3 -fno-builtin` and a renamed
symbol. Clang compiles it at `-O3` for the native reference. Both remelt
binaries use `--opt` and Ohm 1.100.0-18 compiles the generated code at
`-O`. The region calls get 100,000 fuel units each.

These measurements used the initial version with the check in the loop.
Nine processes per mode rotated order. Each process ran 8,192 comparisons
in one 8 KiB region. The previous checksum selects a length between 3,841
and 4,096. Equal ranges alternate with a difference in the final byte.
All processes returned checksum 352190464.

| CPU milliseconds per process | Minimum | Median | Maximum |
| --- | ---: | ---: | ---: |
| Clang compiling musl | 39.059 | 85.771 | 125.782 |
| Scalar view | 84.443 | 115.606 | 272.554 |
| Grouped view | 4.455 | 9.579 | 34.889 |

The shared host produced considerable timing variation. This comparison
measures the scalar musl source and long matching prefixes. System libc
implementations may use architecture-specific instructions. Small spans
and differences near the start provide fewer opportunities to skip work.

### Short spans, early mismatches and aliasing

Run `python3 scripts/bench-scan.py --cases MEMCMP_C BASELINE CANDIDATE`.
Optional intermediate compilers go between the baseline and candidate.
All versions use the same musl IR. The first range starts at offsets
1 through 28 in an 8,256-byte allocation. The second starts 4,096 bytes
later except in the aliasing cases. A deterministic pseudorandom sequence
controls offsets, lengths and mismatch positions. Each call checks its
result against the expected byte difference before accumulating a
checksum. All checksums agreed for each workload.

The scalar version emitted 37,878 bytes of Rust and the final version
38,529 bytes, an increase of 651 bytes. GNU `size` reported 322,477 and
323,418 bytes of text respectively, including the same driver and runtime.

Each column gives median process CPU milliseconds for 15 runs with
rotating case and compiler order. The intermediate versions checked
only on loop entry. They grouped the first chunk immediately above
16 bytes or starting at 64 bytes. The final version also starts at
64 bytes and evaluates the first chunk one lane at a time.

| Workload | Calls | Scalar | Above 16 | At least 64 | Final |
| --- | ---: | ---: | ---: | ---: | ---: |
| 0–15 bytes | 450,000 | 29.975 | 26.335 | 35.160 | 29.488 |
| 17–63 bytes | 450,000 | 46.740 | 47.211 | 65.198 | 51.889 |
| 4,096 bytes, mismatch at 0–15 | 450,000 | 27.000 | 41.608 | 45.041 | 24.765 |
| 17–4,096 bytes, random mismatch | 14,000 | 31.373 | 7.552 | 6.665 | 7.096 |
| 4,096 bytes, identical pointers | 6,000 | 61.769 | 5.341 | 7.589 | 5.339 |
| 4,096 bytes, one-byte overlap shift | 6,000 | 53.691 | 6.207 | 8.476 | 6.864 |

The final version avoided repeated chunk probes after an early mismatch.
For 17–63 bytes its median was still 11% above the scalar baseline.
The ranges overlapped substantially on the shared host, from 21.168
through 94.353 ms for scalar and 31.575 through 91.659 ms for final.
No speedup is assumed for these short inputs.
