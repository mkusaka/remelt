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

## Forward copy loops

The [loop matcher](../src/copy_loop.rs) checks the two pointer PHIs,
their backedges, constant increments, the exact load/store or intrinsic
copy sequence, and the unsigned destination bound. On eligible loops the
[generated helper](../src/copy_prefix.rs) copies complete iterations
before the final one. Executing the final iteration normally preserves
live-out values, the exit comparison and any final trap.

The helper checks the full ranges and fuel before changing the machine.
A source in immutable guest storage is disjoint from writable memory.
For forward overlap, copying the original range once can change the
result. The helper repeats the already available prefix, doubling the
available length at each step. If the gap is smaller than the stride,
or a required scalar load would see an uninitialized byte, execution
falls back to the original loop. Intrinsic copies transport initialization
state along with the data.

The [symbolic model](../proofs/copy_prefix.py) checks progress, fuel and
pointwise memory effects under the matched-loop and validated-range
assumptions. The [generated tests](../tests/generated.rs) compare guest
memory and outcomes at fuel boundaries, reject near matches and exercise
the immutable-source guards. These are bounded fixtures and conditional
lemmas. The implementation of the matcher is outside the induction.

### LZ4 copy measurements

The measured build preceded the immutable-source extension and the
buffer import change below. Its inputs and outputs occupied one writable
guest allocation.

This LZ4 comparison reused the word-access executable above. The new Rust
source differed only in the helper and ten call sites, four in compression
and six in expansion. The same driver and optimized one-thread settings
produced a 602,536-byte executable, up from 599,616 bytes. One build used
16.00 child CPU seconds and 209,860 KiB peak RSS.

The experiment used the fixture above with 512 generated or 16,384 native
calls per process. All processes ran on the same logical CPU. Each of 12
rounds ran native, previous and candidate in that order or the reverse,
alternating every round. All final byte comparisons passed. Values are
median child CPU µs per call and the observed range.

| Operation | Native | Previous | Copy prefix |
| --- | ---: | ---: | ---: |
| Compress | 9.81 (3.80–20.38) | 346.88 (101.24–683.74) | 200.54 (100.59–492.93) |
| Expand | 1.40 (0.60–13.67) | 127.36 (39.68–361.66) | 88.15 (29.91–463.14) |

The ranges overlap substantially between generated versions. Only six of
the twelve expansion rounds favored the candidate. These timings cannot
establish a reliable speedup on the shared host.

A separate untimed build counted dynamic block entries on one call in
each direction. To reproduce the counts, instrument each literal
`m.charge(N)?;` block entry in the generated dispatcher with a counter
keyed by source line. At each `let advance=copy_prefix(...)` record
`advance` and divide by the fifth argument (stride) to count the skipped
iterations. Run the same driver with a batch of one and check the output
against the native fixture. Counts include blocks inside local loops.

| Operation | Executed blocks | Skipped iterations | Batched bytes |
| --- | ---: | ---: | ---: |
| Compress | 4,346 | 42 | 336 |
| Expand | 1,700 | 4 | 32 |

This fixture spends few iterations in eligible copies. In compression,
blocks 12 and 13 of `LZ4_compress_fast_extState` accounted for 2,160
entries. They already share a local loop. Each pass through block 13
checks three loads and a store. Both directions also stage and commit the
entire host region, even when the output is much shorter.

## Reusing a checked location

A split dispatch arm may retain a storage slot from a successful load
for a later store of the same width to the same pointer register.
Only register arithmetic, casts, address calculations and loads can
intervene. Redefining the pointer rejects the match. No write moves
ahead of an intervening read or trap, even when two pointers alias.
A read-only source remains readable and the store still fails at its
original position. The [model](../proofs/saved_location.py) checks range
and frame conditions, trap order and little-endian lanes, assuming the
ordinary lookup contract and no intervening storage mutation.

The LZ4 fixture exposed 16 pairs in compression and none in expansion.
Each visit to compression block 13 removes one redundant allocation
lookup, giving 1,080 fewer lookups in that block for this input. The
candidate used the same baseline and driver as the copy measurements,
with only location reuse added. The executable grew from 602,536 to
606,872 bytes. One compiler run used 20.51 child CPU seconds with
214,860 KiB peak RSS.

The first trial used the 12-round settings above. The second compared
only the generated executables over 24 rounds, reversing order every
round and using 1,024 calls per process. Every output matched the native
fixture. Cells show median child CPU µs per call and the observed range.

| Operation | Rounds | Native | Copy prefix | Saved location |
| --- | ---: | ---: | ---: | ---: |
| Compress | 12 | 12.00 (4.19–133.13) | 422.13 (166.54–898.49) | 372.79 (102.26–789.97) |
| Expand | 12 | 2.22 (0.58–5.98) | 66.89 (32.60–479.02) | 78.38 (38.07–589.46) |
| Compress | 24 | — | 366.57 (98.75–636.91) | 216.37 (79.69–826.81) |
| Expand | 24 | — | 66.56 (38.23–243.51) | 77.72 (39.70–379.79) |

The candidate had lower compression times in 7 of 12 and 14 of 24
paired rounds. Expansion medians increased despite an unchanged guest
expansion path. These noisy timings leave the size of any speedup
uncertain. Native code remains substantially faster.

### Counting eliminated lookups

The [source comparison](../scripts/count-saved-lookups.py) replaces every
paired update with the corresponding ordinary load and store. It checks
width, pointer and dispatch block and requires the reconstructed source
to match all baseline lines after removing the helper. For a successful
execution, every matched store necessarily addresses mutable storage.
Its preceding load resolves a location once in either implementation.
The rewritten store reuses that slot, saving one logical guest location
lookup. Compiler optimizations may affect the number of CPU instructions.

Keep two generated Rust files with the same driver and fixture, differing
only in this optimization. Run the traced baseline once in each direction,
checking each result against the native bytes before counting the traces.
Use the same one-call driver as for the block-entry experiment above.

```sh
python3 scripts/count-saved-lookups.py --instrument before.rs > trace.rs
rustc --edition=2024 -Funsafe-code -Dwarnings trace.rs -o trace
./trace encode 1 > compressed 2> encode.log
./trace decode 1 > expanded 2> decode.log
cat expanded compressed | cmp - fixture
python3 scripts/count-saved-lookups.py before.rs after.rs encode.log decode.log
```

The source comparison recovered all 16 original pairs. On the same
4,096-byte input the trace counted 1,354 eliminated lookups per
compression, with 1,080 in block 13 and 136, 71, 66 and one in the
other four visited blocks. Expansion eliminated zero lookups. This
count covers successful scalar stores in the traced execution only.

## Importing initialized buffers

The shared adapter asks each machine to initialize the input from
the caller's bytes in one pass. The general machine issues a stack
allocation through its normal size, ID and live-byte checks. The leaf
machine keeps the input in its existing separate buffer slot. Both
machines own the copied bytes. The commit check and fuel policy are
unchanged. This also removes a code-generator text substitution.

The observations here predate dense staging. Run `python3 -B scripts/bench-buffer-import.py` on Linux with Ohm and
mold. It compiles the previous allocate-then-fill sequence and the new
import method together with the actual runtime. A trial stages 64 MiB
in batches of the indicated size. The machine escapes to a compiler
barrier and the last byte contributes to a checked sum. Measurements
include process startup, allocation, charging, import, the final byte
load and deallocation. They exclude guest execution and copy-back.
Each run uses one warmup and nine measured trials per mode in alternating
order on one logical CPU.

| Batch | Run | Allocate then fill, median CPU ms | Direct import, median CPU ms |
| --- | --- | ---: | ---: |
| 4 KiB | 1 | 9.510 | 7.868 |
| 4 KiB | 2 | 48.908 | 19.727 |
| 64 KiB | 1 | 12.954 | 8.224 |
| 64 KiB | 2 | 56.996 | 48.461 |
| 1 MiB | 1 | 19.617 | 35.651 |
| 1 MiB | 2 | 45.187 | 35.652 |

CPU time varied substantially on this shared host. The 1 MiB comparison
reversed direction on replay. These observations do not establish a
consistent speedup or an end-to-end library performance bound.

## Keeping loop registers across two-block iterations

A split dispatch arm can enter the first or second block of a paired
loop. For a short eligible pair the generated code snapshots up to 16
frame slots before choosing the entry. Each assignment updates a Rust
local. An ordinary exit copies the locals back once, including entry
values of any definitions skipped by that execution. Eligibility requires
a tuple-compatible PHI group in the first block and no PHI in the second.
The matcher excludes calls, continuations, self-edges, changes to storage
layout and other operations outside the supported instruction list.
Guest memory effects, predecessor selection and fuel charges stay in
their original positions. A trap discards the current execution frame.

The [symbolic model](../proofs/loop_slots.py) checks the pointwise
induction step, entry and exit mapping, a parallel swap and observations
at a branch or effect. It assumes correct operand routing and unchanged
execution order. The [generated tests](../tests/generated.rs) exercise
both entries, both exits, swapped PHIs, guest memory, division by zero
and every fuel budget up to the successful cost of each finite example.

For the LZ4 fixture, the [trace comparison](../scripts/count-loop-slots.py)
reverses the snapshot rewrite and requires the reconstructed source to
match the entire baseline. Supply two trusted Rust files containing the
same benchmark driver and differing only by this transformation. Use
successful traces and verify the output against the native fixture.

```sh
python3 scripts/count-loop-slots.py --instrument before.rs > trace.rs
rustc --edition=2024 -Funsafe-code -Dwarnings trace.rs -o trace
./trace encode 1 > compressed 2> encode.log
./trace decode 1 > expanded 2> decode.log
cat expanded compressed | cmp - fixture
python3 scripts/count-loop-slots.py before.rs after.rs encode.log decode.log
```

Ten arms matched. Only the pair at compression blocks 12 and 13 ran
on this fixture. Each member ran 1,080 times in 65 visits to the pair.
The 12 tracked frame slots previously received 12,960 assignments.
The transformed arm makes 780 initial reads and 780 exit assignments.
The body still performs the original assignments to local variables.
Expansion visited none of the transformed arms. These counts measure
source operations in the recorded run, independent of register allocation.

The timing trial reused the copy-prefix executable and replaced only
its dispatcher. Both executables used the earlier region import and
preceded same-address location reuse. The candidate grew from 602,536
to 604,552 bytes. One build consumed 19.90 child CPU seconds and peaked
at 215,552 KiB RSS. The 12-round trial used 512 calls per generated
batch and 16,384 per native batch, reversing order every round on a
single logical CPU. Every output matched. Values show median child CPU
µs per call and observed ranges.

| Operation | Native | Copy prefix | Loop snapshots |
| --- | ---: | ---: | ---: |
| Compress | 10.62 (3.21–17.85) | 318.97 (101.32–1,679.23) | 212.76 (101.20–615.04) |
| Expand | 1.66 (0.67–4.33) | 138.07 (37.25–764.01) | 128.05 (46.52–543.50) |

Seven compression pairs favored the candidate. Five expansion pairs
favored it despite the unchanged dynamic path. The measurements show
substantial host variation and cannot establish a stable speedup.

### Reusing invariant allocation IDs

In a snapshotted pair, each assigned register has a temporary or loop
binding. A remaining frame register is therefore invariant. The matcher
uses this fact for a second-block load whose pointer is a unique local
GEP from such a frame register. A successful GEP retains the allocation
ID. The loop cannot allocate, release or relocate storage. The generated
code probes offset zero of each eligible base once on entry, so even an
out-of-range base offset can later produce a valid derived address.
An unsuccessful probe defers to the ordinary load at its original
position. Every load checks its own byte range and reads current
initialization bits and bytes, including changes through aliases.

The [loop model](../proofs/loop_slots.py) checks the ID and offset after
a successful GEP, the range test and deferred access under an invariant
allocation map. Generated tests include a skipped invalid pointer, a
negative offset, overflow, overlapping updates, read-only and
uninitialized data, and a redefined base in hand-built IR.

In the LZ4 dispatcher, two pairs each gained two probes and two load
sites. Removing the probes and expanding the original calls recovers the
previous dispatcher. The earlier trace maps by block order with all 306
literal block charges unchanged. Only blocks 12 and 13 of the two
eligible pairs were visited. In this call the hash table and input
region both had mutable guest allocations. Two matched loads across
1,080 tail executions previously required 2,160 location lookups.
Two probes on each of 65 entries instead require 130. Expansion has
no matched sites. These are projected source-level counts for the
recorded fixture. They exclude range checks, cold fallbacks and other
loads. No end-to-end timing improvement is inferred.

## Dense staging and transactional commit

The general runtime stores a fully initialized host input in a private
byte vector until it needs optional cells. Copying from a tracked source
can introduce uninitialized cells, so the destination converts to the
tracked representation before that transfer. The commit path can publish
an intact dense buffer with one slice copy after successful execution
and the final fuel charge. A tracked buffer still uses the original
validation pass before publishing any result.

Run `python3 scripts/bench-buffer-commit.py BEFORE_SRC AFTER_SRC` with
the two source directories, Linux, Rust and mold. The script compiles
both adapters into one executable. A batch performs 2,048 calls on a
16,416-byte buffer. Each call reads and updates a moving 64-bit window.
The fallback case also copies a missing byte into that window, checks
that reading it fails, then writes the correct byte. Each of eight
rounds reverses the run order. Python independently computes and checks
all output bytes. Child CPU time includes process startup and output.

| Case | Previous CPU µs min / median / max | Dense CPU µs min / median / max |
| --- | ---: | ---: |
| Initialized | 34.809 / 67.824 / 217.168 | 1.724 / 5.542 / 29.395 |
| Fallback | 28.917 / 41.467 / 144.360 | 27.139 / 58.796 / 104.120 |

On this shared host the dense case reduced CPU time across the observed
range. The fallback median increased with substantial overlap between
runs. In that case each invocation converts its entire private vector
once, even though only a single uninitialized byte is transferred.

Two LZ4 trials used 16 rounds each, reversing the order of native,
previous and dense binaries every round. Each trial pinned all three
processes to one logical CPU, with a different CPU for the second
trial. Each native batch used 16,384 calls. The generated batches used
512 calls in the first trial and 1,024 in the second. Every result
matched the native fixture. Replacing the four changed templates in the
candidate with the older versions recovered the previous source exactly.
The candidate runtime also recognized an address cast absent from the
guest. The generated dispatcher and driver were identical.

| Trial | Operation | Native CPU µs median | Previous | Dense |
| --- | --- | ---: | ---: | ---: |
| 1 | Compress | 4.718 | 154.343 | 130.966 |
| 1 | Expand | 1.134 | 109.634 | 73.543 |
| 2 | Compress | 5.726 | 141.880 | 133.629 |
| 2 | Expand | 1.968 | 84.566 | 74.833 |

Both trials had lower dense medians. The ranges overlap and the
generated calls remain far above the 2× native target. By ratio of
medians, compression took 23–28 times native CPU time and expansion
38–65 times. Dense compression in the first trial ranged from 89.486
to 866.879 µs per call, illustrating contention on the shared host.

One optimized build used 14.68 versus 14.78 child CPU seconds and
218,324 versus 216,860 KiB peak RSS. The binary grew from 609,136 to
610,152 bytes. Sampling Linux VmHWM every 5 ms in three further batches
of 1,024 calls yielded maxima of 1,296 versus 1,292 KiB for compression
and 1,256 versus 1,248 KiB for expansion. Differences this small do
not establish a process memory improvement.

## Memory operations on the fixture

The [counter](../scripts/count-codec-memory.py) replays successful
block-entry traces against the source that supplied their line numbers.
Use the same split LZ4 dispatcher and driver as above. The guest has no
continuation inside the counted instruction sequences. Keep the fixture
check before interpreting the events.

```sh
python3 scripts/count-loop-slots.py --instrument generated.rs > trace.rs
rustc --edition=2024 -Funsafe-code -Dwarnings trace.rs -o trace
./trace encode 1 > compressed 2> encode.log
./trace decode 1 > expanded 2> decode.log
cat expanded compressed | cmp - fixture
python3 scripts/count-codec-memory.py generated.rs encode.log decode.log
```

The recorded dispatcher's text was identical after replacing the runtime
and helper templates. Each count weights an emitted operation by the
number of visits to the corresponding charged block. Counts exclude
helper internals and do not measure time spent in each operation.

| Operation | Compress | Expand |
| --- | ---: | ---: |
| Charged blocks | 4,346 | 1,700 |
| Guest pointer arithmetic | 5,798 | 2,063 |
| Pointer comparisons | 1,786 | 873 |
| Ordinary loads at 8 / 16 / 32 / 64 bits | 130 / 0 / 1,555 / 889 | 270 / 206 / 0 / 147 |
| Ordinary stores at 8 / 16 / 32 / 64 bits | 268 / 274 / 68 / 109 | 2 / 69 / 0 / 147 |
| Loop loads | 2,160 | 0 |
| Other reads that save a location | 274 | 0 |
| Writes to a saved location | 1,354 | 0 |
| Explicit copy calls | 1 | 434 |

All ordinary loads and stores in this trace have a standard word width.
The count does not distinguish dense and tracked addresses. The
compression loop includes a tracked hash table and the host region
starts dense. Expansion uses no guest stack array.

## Dense word accesses

After resolving the entire range, the runtime decodes dense windows
of one, two, four and eight bytes with direct little-endian operations.
It masks the decoded value even when a partial bit width uses one of
those windows. Stores use direct transfers for 8, 16, 32 and 64 bits.
Other widths retain the masked byte-prefix copy. The optimized x86-64
binary still contains calls to `memcpy` for general widths. Its standard
dense word paths avoid the previous dynamic-length copy.

The [window benchmark](../scripts/bench-word-windows.py) compiles two
trusted runtime snapshots together. Run it with the paths of the previous
and new `src/runtime.rs`, in that order. It repeatedly accesses a 4 KiB
allocation at a moving offset, rotating among the four word widths every
16 iterations. Each process performs one million load and store pairs.
It compares the checksum of all reads across both revisions and both
representations. Each mode used 16 rounds with alternating order.

| Storage | Previous CPU ms min / median / max | Direct CPU ms min / median / max |
| --- | ---: | ---: |
| Dense | 16.740 / 38.886 / 101.126 | 12.633 / 26.655 / 68.872 |
| Tracked | 12.651 / 34.650 / 107.295 | 19.413 / 34.993 / 109.387 |

Repeating the two 16-round LZ4 trials above with only the dense word
operations changed gave these median child CPU times. All results
matched the native fixture.

| Trial | Operation | Native µs | Previous | Direct words |
| --- | --- | ---: | ---: | ---: |
| 1 | Compress | 6.043 | 135.038 | 123.255 |
| 1 | Expand | 1.351 | 77.560 | 37.367 |
| 2 | Compress | 8.572 | 226.460 | 167.288 |
| 2 | Expand | 1.486 | 62.762 | 64.091 |

Compression medians were lower in both trials. The expansion medians
changed direction and the ranges overlapped substantially. These runs
do not establish a reliable speedup. The executable grew from 610,152
to 610,528 bytes.

## Reusing a copy destination lookup

Once the runtime resolves the entire destination, an equal source
allocation ID selects that same live slot. The source offset and end
still require independent checks. A different ID uses the original
lookup, and read-only sources retain their separate path. The partial
overlap check runs after both range checks.

To count these decisions on a successful trace, insert
`eprintln!("copy {} {}", dest >> 32 == src >> 32, n);` immediately
before the branch that binds `(s, source)` in the generated runtime.
Repeat the one-call fixture check above and group identical messages.
The expansion trace recorded 435 copies of 16 bytes and one of five.
Compression recorded 19 copies of 16 bytes, one of 32 and one of five.
All reported equal IDs. Counts include copies inside helpers. They
measure avoided calls to the location resolver, which can otherwise
resolve a fresh slot without a map search.

Two 16-round comparisons against direct dense word accesses used the
same batch sizes as above. Each run matched the native bytes.

| Trial | Operation | Native µs | Previous | Reused slot |
| --- | --- | ---: | ---: | ---: |
| 1 | Compress | 9.760 | 250.284 | 171.545 |
| 1 | Expand | 1.358 | 61.655 | 54.033 |
| 2 | Compress | 4.686 | 145.734 | 193.725 |
| 2 | Expand | 2.797 | 76.168 | 62.337 |

Median child CPU time fell for expansion in both trials. Compression
changed direction. The host was busy, with the previous compression
batch averaging as much as 3,806 µs per call during the first trial.
These observations do not establish a speedup. Binary size increased
from 610,528 to 610,752 bytes.

## Dense 16-byte moves

The fixed-width branch reads the entire 16-byte source into a value
before writing the destination. It runs after the same bounds and
overlap checks as the variable-width branch. A same-allocation move
can overlap in either direction. The tracked representation retains
the general copy to propagate initialization markers.

In the optimized x86-64 LZ4 driver, disassemble `Machine::copy` with
`objdump -d` and locate `Machine4copy` in the mangled symbol. The
dense path for length 16 used one unaligned
`movdqu` load followed by one `movdqu` store. Other lengths still
called `copy_within`. The executable grew from 610,752 to 610,888 bytes.
An earlier conversion through `try_into` generated multiple scalar
accesses and a stack spill on this toolchain.

The runs below used the same fixture and batch sizes as the slot reuse
comparison. Each trial measured 16 rounds of child CPU time per call.
Only the dense move branch changed between the generated drivers.
Every output matched the native bytes.

| Trial | Operation | Native µs | Reused slot | Fixed-width move |
| --- | --- | ---: | ---: | ---: |
| 1 | Compress | 5.239 | 239.937 | 310.364 |
| 1 | Expand | 2.176 | 87.276 | 98.959 |
| 2 | Compress | 6.012 | 96.503 | 89.467 |
| 2 | Expand | 3.569 | 124.38 | 87.528 |

For both operations, the candidate median was higher in the first
trial and lower in the second. The fastest
observed expansion batches took 37.863 and 46.728 µs per call with
general copies, versus 26.531 and 27.772 µs with fixed-width moves.
The ranges overlap substantially on the busy host. The assembly
confirms removal of the general copy call on the selected path.
These measurements do not establish an end-to-end speedup.

### Rechecking allocation IDs for moving pointers

An address carried by a loop can change allocation on every visit.
When the same pair has an invariant probe for another load of the
same width, the generator can reuse it after comparing both current
allocation IDs. It takes the offset from the moving pointer, checks
the entire range and reads the current bytes. A failed probe or ID
mismatch goes through the original location resolver at the load.
The loop body can retain no allocation-changing instructions.

The [loop model](../proofs/loop_slots.py) compares the result for
an arbitrary moving pointer and an independently chosen probe.
Removing the ID guard or using the probe's offset yields a counterexample.
Generated tests switch between guest buffers, uninitialized storage,
read-only globals and invalid allocation IDs.

The LZ4 dispatcher gained one guarded load in each of the two paired
search loops. On the earlier compression trace one of the sites ran
1,080 times. The other site and both sites during expansion were cold.
This is a count of opportunities, before the runtime guard.

The two trials used the same batches as the dense move comparison.
Each row gives median child CPU time per call over 16 rounds. All
output bytes matched the native fixture. Only the two load expressions
changed in the generated drivers.

| Trial | Operation | Native µs | Previous | Guarded load |
| --- | --- | ---: | ---: | ---: |
| 1 | Compress | 10.138 | 228.148 | 130.694 |
| 1 | Expand | 1.241 | 68.364 | 42.470 |
| 2 | Compress | 6.088 | 163.995 | 233.625 |
| 2 | Expand | 1.977 | 80.575 | 82.825 |

The executable grew from 610,888 to 612,008 bytes. Both comparisons
changed direction, even for expansion where neither site ran. The
measurements do not establish a speedup.

## Forward edges with one predecessor

Two to four adjacent blocks can share one dispatch arm when each
interior block has only its immediate predecessor as a possible entry.
The generator checks branch targets, normal and exceptional invoke
targets and local throw destinations. Calls, continuations, returns
and unwind operations are excluded from the joined bodies. The matcher
preserves the existing local loops and stops at group boundaries.
An unconditional forward edge falls through to the next charge.
A conditional side exit returns to the dispatcher. PHIs, memory
operations and fuel charges remain in their original order.

The [loop model](../proofs/loop_slots.py) checks preservation of a
previously marked external entry and the effect of a joined step
with and without a conditional exit. Its block transition abstracts
the predecessor, registers, memory, fuel and traps. The tests compare
generated results with the interpreter at every fuel budget up to
completion on a path with a second entry to a PHI block.

Use the earlier successful trace procedure with the baseline
immediately before this change and the same driver in both files.
The [comparison script](../scripts/count-forward-edges.py) checks
conditional exit guards and reconstructs the original source lines.

```sh
python3 scripts/count-forward-edges.py before.rs after.rs encode.log decode.log
```

The LZ4 dispatcher joined 119 edges. Earlier traces mapped by block
order with all 306 charges unchanged. The projected number of inner
matches dropped by 616 during compression and by 738 during expansion.
These are source-level counts. Machine-code branches can differ.

The timing comparison kept the earlier runtime and changed only
the dispatcher. Each row reports the median child CPU time per call
in 16 rounds with the same batches as the preceding experiment.
Every output matched the native fixture.

| Trial | Operation | Native µs | Previous | Joined edges |
| --- | --- | ---: | ---: | ---: |
| 1 | Compress | 5.492 | 103.299 | 103.484 |
| 1 | Expand | 2.478 | 111.380 | 107.576 |
| 2 | Compress | 5.786 | 145.955 | 103.897 |
| 2 | Expand | 1.147 | 39.785 | 35.389 |

The executable shrank from 612,008 to 611,608 bytes. The expansion
median fell in both trials, while compression was nearly unchanged
in one trial. The overlapping ranges do not establish a speedup.
An earlier variant that guarded every potential interior entry and
side exit increased both compression medians and was discarded.
