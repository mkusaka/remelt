# Compression and expansion cost

These optional Linux benchmarks compare generated `run_with_region` calls
with Clang `-O3`. They do not replace the full compatibility matrix.
Use a little-endian host with a 64-bit C `unsigned long`, Clang and matching
LLVM tools, mold, tar, Python 3 and Rust. Supply one or two trusted
Remelt executables. With two, the script runs native, baseline and
candidate in rotating order.

```sh
python3 scripts/bench-codecs.py lz4 LZ4_DIR BASELINE CANDIDATE
python3 scripts/bench-codecs.py zlib ZLIB_ARCHIVE BASELINE CANDIDATE
python3 scripts/bench-locate.py OLD_RUNTIME_RS NEW_RUNTIME_RS
```

The LZ4 directory contains the pinned `lz4.c` and `lz4.h` from
[the round-trip test](../scripts/compat-lz4-roundtrip.sh). The zlib input
is the [v1.3.1 source archive](../scripts/zlib-source.sh). Both are
digest-checked locally. The last command takes trusted copies of
`src/runtime.rs` from the two revisions and builds them into a single
program, alternating which implementation runs.

The driver creates a 4,096-byte input with 16 pseudo-random bytes followed
by 48 periodic bytes per 64-byte block. Native code creates the compressed
fixture and checks a round trip. Each measured process repeats one direction
on the same input. Every call checks the output length or return status,
and each process returns its complete final output for byte comparison.
The generated driver also checks that the input remains unchanged.
The native process includes fixture setup. The generated process includes
staging and commit of a 16,416-byte region on each invocation. Both include
process startup and output. Results use child process CPU time per call.
LZ4 uses 16,384 native or 128 generated calls per process. Zlib uses
2,048 native or 8 generated calls. The unequal batch counts amortize
startup differently, particularly for short decompression runs.

For translation, Clang emits scalar IR at `-Os` for LZ4 and `-Oz` for zlib.
LLVM internalization and global DCE retain code reachable from the two
public entries. Remelt applies `--opt` and, for zlib, `--zero-malloc`.
Rust uses `-O`, aborting panics and one code generation unit for LZ4 or
16 for zlib. Building the generated libraries can consume substantial
time and memory. Compilation is outside the timings.

## Local observations

The host ran Linux x86-64 with Clang 19.1.7, Ohm 1.100.0-18 and mold.
The LZ4 payload compressed to 1,627 bytes. The following 12-round
comparison used one logical processor. The candidate checks whether
the allocation ID still matches the guessed dense slot before falling
back to the stack search or heap map.

| LZ4 operation | Native CPU µs min / median / max | Original lookup | Direct slot check |
| --- | ---: | ---: | ---: |
| Compression | 3.805 / 10.181 / 26.366 | 258.242 / 1,017.285 / 2,921.055 | 283.055 / 859.508 / 2,660.711 |
| Expansion | 0.869 / 1.223 / 5.806 | 93.172 / 163.528 / 531.078 | 113.922 / 200.379 / 1,873.633 |

A separate 16-round run with larger batches and no processor pinning
reversed both directions. The median changed from 531.036 to 694.909 µs
per compression and from 161.239 to 154.968 µs per expansion. That run
used 1,024 compressions or 2,048 expansions per process. These results do
not show a reliable whole-codec speedup.

Zlib compressed the same payload to 1,358 bytes. A separate 12-round
baseline used two logical processors and one rustc frontend thread.
Generating optimized Rust from the larger Clang `-O2` IR was followed by
a compiler process being killed during the one-unit Rust build. The
reported run used the smaller `-Oz` IR and 16 Rust code generation units.

| Zlib operation | Native CPU µs min / median / max | Original lookup CPU µs min / median / max |
| --- | ---: | ---: |
| Compression level 1 | 97.792 / 172.184 / 320.483 | 5,089.000 / 8,706.500 / 16,203.125 |
| Expansion | 8.110 / 12.381 / 24.654 | 1,080.125 / 1,388.000 / 2,822.375 |

For a more focused comparison, the allocation benchmark performs one
million store/load pairs across eight interleaved stack and heap
allocations. It checks the sum of all loaded words. With 24 alternating
rounds on one logical processor, the original lookup took
25.247 / 50.097 / 159.533 ms (minimum / median / maximum). The
[direct slot check](proof-memory.md#extracted-range-checks) took
16.797 / 25.336 / 87.957 ms. An earlier run had medians of 50.767
and 25.530 ms respectively. This isolates the benefit of a matching ID.
It does not predict the result of a call that also stages shared storage,
executes a large dispatcher or performs frequent allocation and release.

Both codec baselines were far outside the proposed 2× native goal.
The shared host showed wide timing variation. Recheck on a quieter
machine before making performance decisions based on the ratios.

## Local loop dispatch

A separate LZ4 build counted entries with a zero continuation just before
the inner program-counter match and counted charges at basic block entry.
The two hottest compression blocks each ran 1,080 times on the fixture
above. In separate single-call runs, the output bytes and charge counts
were unchanged after converting adjacent reciprocal branches and
self-edges to local Rust loops.

| Operation | Charged entries | Inner matches before | Inner matches after |
| --- | ---: | ---: | ---: |
| Compression | 4,388 | 4,388 | 2,207 |
| Expansion | 1,704 | 1,704 | 1,646 |

These are source-level dispatch counts. The compiler can also eliminate
control flow. Without the counters, 12 rotating rounds on one logical
processor measured compression medians of 329.543 and 372.047 µs
before and after, and expansion medians of 121.188 and 110.368 µs.
The before and after compression ranges were 229.195–1,396.188 and
225.523–925.406 µs. The executable text grew from 659,921 to 662,296
bytes. The dispatch reduction is measurable, but these timings do not
show a consistent speedup.

## Bounding the register file at dispatch

Each generated block group handles one function. Its inner dispatcher
borrows a fixed-size prefix of the current frame's register vector with
`first_chunk_mut::<N>()` before matching the program counter. A missing
prefix yields an error. A successful borrow aliases the original registers,
so writes are visible to subsequent blocks. Calls and returns can replace
the frame. Each new dispatch checks the new frame, including continuations.
This exposes the function's register count to rustc without copying a vector.

To compare two compiler builds, build Remelt in two source trees with
`cargo build --locked --bin remelt`, one before the register change and
one after it. Supply both resulting binaries and the LZ4 directory above.
The build-only mode compiles both generated sources in sequence under
the same filename, first at default optimization and then with `-O`.
It checks each executable against both native outputs.

```sh
python3 scripts/bench-codecs.py lz4 LZ4_DIR BASELINE CANDIDATE --builds
```

For a toolchain supporting `-Zthreads=1`, set
`REMELT_BENCH_ONE_THREAD=1` to match the frontend setting below.
Leave it unset on stable Rust.

For the reachable 306-block LZ4 fixture above, an isolated trial compared
the earlier vector indexing with a prototype of the prefix borrow. It
used the same generated Rust and driver except for that binding. The final
emitter spells the short-frame diagnostic differently. Both variants
matched native compression and expansion at both optimization levels.
The commands used one frontend thread, one code generation unit, aborting
panics, mold, no debug information and no symbol stripping. A Linux
`wait4` launcher measured compiler process CPU time and maximum RSS.
File bytes refer to the complete linked executable.

| Rust build | Register access | CPU s | Peak KiB | File bytes |
| --- | --- | ---: | ---: | ---: |
| Default | Vector | 14.107 | 203,956 | 1,306,648 |
| Default | Fixed prefix | 6.371 | 204,880 | 1,004,360 |
| `-O` | Vector | 19.195 | 242,288 | 915,536 |
| `-O` | Fixed prefix | 10.502 | 221,948 | 590,512 |

Each row is one compilation on the same busy host. The unoptimized
peak RSS rose slightly. Repeated runs are needed to quantify timing
differences. This measures the Rust build, separately from execution.

## Guest pointer comparisons

The LZ4 match search advances the read pointer and checks it against
the input limit on each attempt. A constant ordering predicate can
compare two 64-bit guest tokens directly after checking that their high
32 bits match. Equality and inequality compare the whole token even
when the allocation IDs differ. The symbolic check in
`proofs/pointer_cmp.py` compares the six runtime arms with a reference
using allocation IDs and unsigned 32-bit offsets.

For the fixed-prefix LZ4 trial above, replacing only the comparison
implementation removed all 107 static calls to `generated::cmp` in the
optimized binary (`objdump -Cd`). GNU `size` reported 428,262 and 427,046
text bytes before and after. Both executables matched the native bytes.

The following CPU medians use the same driver, alternating the order
of the two executables in each round. Each cell is in µs per call.

| Calls per round | Rounds | Compress before | Compress after | Expand before | Expand after |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 128 | 12 | 429.86 | 410.36 | 109.73 | 154.74 |
| 1,024 | 8 | 505.59 | 493.39 | 117.09 | 84.94 |

The longer compression runs ranged from 180.89 to 1,325.08 µs before
and 161.40 to 832.19 µs after. The expansion medians changed direction
between trials. The measurements establish a smaller executable and
fewer call sites but leave the overall speed impact uncertain.

## Keeping short-lived values inside a dispatch arm

The split dispatcher now uses Rust bindings for registers defined and
read entirely in an eligible block. It preserves the original expression
order, branch targets, fuel charges and frame size. Calls, PHIs and
unwind transitions stay on the frame path. See the
[register model](proof-ssa.md#block-local-registers).

On the reachable LZ4 fixture above, 597 local bindings reduced literal
`r[index]` references in the generated source from 4,147 to 2,880. The
Rust text before adding the driver grew from 141,178 to 142,299 bytes.
The counts describe static source expressions, including destinations.

Repeat the `--builds` comparison above with binaries built immediately
before and after the local-binding change. This trial reused the same
LZ4 IR and native fixture for both binaries and used the same driver and
one-thread compilation settings as the register-prefix experiment.

| Rust build | Bindings | CPU s | Peak KiB | File bytes |
| --- | --- | ---: | ---: | ---: |
| Default | Frame only | 11.631 | 210,132 | 1,080,384 |
| Default | Block locals | 8.573 | 194,980 | 1,069,680 |
| `-O` | Frame only | 22.492 | 215,172 | 589,248 |
| `-O` | Block locals | 16.833 | 207,952 | 584,480 |

All four executables matched native output for both operations. Each
row is a single compiler run on a busy host. These figures describe
build cost and file size. They do not measure codec throughput.

## Guest word accesses

The next comparison changes only the runtime in the LZ4 generated
source. It keeps the dense allocation check inline, moving the sparse
lookup into a separate function. Loads and stores of 8, 16, 32 and 64
bits use fixed byte counts after the ordinary guest range check. The
load still checks initialization of each byte. Other widths retain
their mask and byte loop.

Both generated executables use the one-thread optimized settings above.
The linked size increased from 584,480 to 599,616 bytes. The ordinary
`bench-codecs.py` runtime comparison provides the same fixture and driver.
For this trial all processes were pinned to one logical CPU. Each row
shows the median child CPU time in µs per call and the observed range
over 12 rounds. The execution order reversed every round. The first
trial ran only the generated executables. The second included the native
reference. Every batch matched the native output bytes.

| Operation | Generated calls per batch | Frame locals | With word paths | Native, 16,384 calls |
| --- | ---: | ---: | ---: | ---: |
| Compress | 512 | 423.38 (151.88–1,237.30) | 251.28 (128.95–752.03) | — |
| Expand | 512 | 168.76 (64.67–360.10) | 118.75 (39.63–293.72) | — |
| Compress | 128 | 908.70 (219.82–1,612.51) | 817.92 (222.84–1,554.36) | 12.98 (5.70–29.33) |
| Expand | 128 | 308.87 (62.60–642.23) | 194.66 (39.02–508.70) | 2.28 (0.58–7.07) |

The medians improved in both trials, but the ranges overlap on this
busy host. The native performance gap remains large. These results
include buffer staging and apply to the measured LZ4 case only.
