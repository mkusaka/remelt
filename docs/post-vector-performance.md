# Performance after fixed-vector support

The local run used a separate copy of revision `0b89316`. Blob IDs for
the parser, vector handling, optimizer, poison lowering, code generator,
branch lowering, runtime and CLI were checked against the upstream commit.
The x86-64 Linux host reported nine processors. Ohm 1.100.0-18, Clang
19.1.7 and mold 2.37.1 were on PATH.

```sh
bash scripts/translation.sh
for i in 1 2 3 4 5; do
    bash scripts/compat.sh --bench
done
```

The comparison used the offline `MUSL_SOURCE` option with the same digest
as the default download. These are existing scalar workloads for comparing
revisions. Neither workload measures SIMD execution or vector throughput.

## Translation

The synthetic module contains 32 functions, 128 blocks and 640 instructions.
Each stage runs in three fresh processes. The elapsed time is the median
and peak RSS is the maximum reported by Linux wait4. Translation includes
process startup and writing Rust source. Rust compilation uses -O and
produces an rlib.

| Stage | Median time | Peak RSS | Output bytes |
| --- | ---: | ---: | ---: |
| Remelt release, --opt | 37.53 ms | 10,496 KiB | 45,888 |
| rustc | 5,133.25 ms | 131,852 KiB | 109,928 |

The 18,207 input bytes translated at about 17,053 instructions per second
for this batch size. The [earlier size recheck](recheck.md) measured
40,486 bytes of source and a 74,834-byte rlib before fixed-arity entry
points. Source grew 13.3% and the rlib grew 46.9%. Translator peak RSS
held steady and compiler peak RSS rose 1.2%. These measurements span
several changes and cannot isolate any one feature. The larger rlib
warrants separate tracking from runtime speed.

## Paired musl execution

Each row uses seven native and seven generated samples of 20,001 calls to
the year wrapper over -10,000 through 10,000. Both use optimized builds.
The Rust caller uses the dynamic name-based API. The columns report medians
within a run, with the generated median divided by its native counterpart.

| Run | Native ns/call | Generated ns/call | Ratio |
| --- | ---: | ---: | ---: |
| 1 | 4.94 | 13.30 | 2.69x |
| 2 | 5.09 | 11.69 | 2.30x |
| 3 | 5.90 | 34.02 | 5.77x |
| 4 | 4.99 | 12.43 | 2.49x |
| 5 | 4.95 | 12.84 | 2.59x |

All paired checksums matched. The median paired ratio was
2.59x, versus 1.79x in the earlier recheck. The one-minute
load average was about 29 at the start of the session and exceeded 42
during the run. The observed slowdown merits a repeat on an idle host.
The spread across pairs (2.30x to 5.77x) and competing
jobs make these results unsuitable for setting a regression threshold.

## Isolating the entry path

Run `bash scripts/compat.sh --bench-direct` with Python 3.9+ on Linux.
The same generated rlib is linked separately to two optimized consumers.
One calls `run("year_probe", ...)`. The other verifies `NAME_1` before
timing and calls `entry_1`. Changing the pinned input or compiler can
change that index. Both provide 1,000 fuel units per call.

The script rotates the starting order of the native, dynamic and fixed
executables over nine rounds. Each process sums the same 20,001-year
sequence 50 times, or 1,000,050 calls. All 27 checksums matched. The table
reports medians and ranges in ns/call. Wall time covers only the loop.
Process CPU time includes startup and output and sums user and system
time from wait4. Its absolute values are not directly comparable with
loop-only measurements.

| Consumer | Wall time | Process CPU time |
| --- | ---: | ---: |
| Native C | 41.02 (6.94–219.34) | 18.88 (7.37–84.92) |
| Dynamic Rust | 293.51 (17.35–778.48) | 117.40 (19.30–197.23) |
| Fixed Rust | 104.81 (21.68–569.99) | 28.09 (11.19–142.38) |

Assembly explains a concrete difference between the consumers. In this
x86-64 build, the dynamic caller loads the address of `run`. Its callee
checks the name length and compares the ten bytes as an eight-byte and a
two-byte value before calling `dag1`. The fixed caller loads the address
of `dag1` directly because rustc inlined the thin `entry_1` wrapper. Both
still execute the same argument-count check, block fuel checks and calendar
arithmetic inside `dag1`. Neither successful path allocates a guest frame.

Use the fixed entry for a known symbol in a repeated-call loop. Keep the
dynamic API for names discovered at runtime. The fixed path removed a call
and name lookup in this build, but the wide overlapping timing ranges
cannot explain how much of the earlier slowdown came from scheduling or
code changes. Do not infer a general speedup factor or remove fuel checks
from this experiment.
