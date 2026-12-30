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
