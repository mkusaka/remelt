# Writable global installation and copying

A writable global starts with every byte initialized. Dense storage uses
one byte per element. A copy from a tracked allocation keeps that storage
only when its source window contains 1, 2, 4 or 8 initialized cells.
Other nonempty tracked transfers expand the entire destination into optional
cells on first use. The conversion may temporarily hold both vectors.
See [memory checks](proof-memory.md) for the representation assumptions.

## Reproduction

Compare the checked-out runtime with the runtime at commit
`2de45425f49afa3e02de9b76b7c5c0a7a8b520a8` using
[the benchmark](../scripts/bench-writable.py) on Linux.

```sh
rustc -V
mold --version
git hash-object src/runtime.rs
python3 scripts/bench-writable.py 2de45425f49afa3e02de9b76b7c5c0a7a8b520a8
```

The recorded run used x86-64 Linux, official rustc 1.100.1, edition 2024,
`-O` and mold 2.37.1. Both runtimes were compiled into one executable.
The baseline runtime Git blob was `6ca501fdbdfda86a54ccf7e4f4442b4b84062e0f`
and the candidate was `def41e1e5f3a63385380364f179c8d28440696bd`.
Use the same compiler for both sides when replaying with Ohm.

Each iteration creates a machine, installs one writable global and checks
the result before dropping it. Copy cases also allocate a tracked stack
source, fill it with a known byte and copy it to the start of the global.
Repeated copies reuse that source and destination. The final read checks
both endpoints. Installation-only cases read one byte.

The script times a fresh child process per batch with `wait4`, adding
user and system CPU time and dividing by the iteration count. Startup and
teardown are included. Sixteen pairs per row alternate which variant runs
first. Times are medians in nanoseconds per iteration. The final column is
the median of the candidate/baseline ratio within each pair, calculated
before rounding. It can differ from the ratio of separate medians.
A ratio above one indicates a slowdown.

| Global bytes | Copy bytes | Copies | Iterations | Baseline ns | Candidate ns | Paired ratio |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 64 | 0 | 0 | 200000 | 377.815 | 216.685 | 0.866 |
| 65536 | 0 | 0 | 6000 | 6039.000 | 2385.000 | 0.385 |
| 64 | 8 | 1 | 100000 | 349.325 | 344.790 | 1.003 |
| 65536 | 8 | 1 | 6000 | 17097.667 | 6755.250 | 0.477 |
| 64 | 8 | 1000 | 1500 | 30672.000 | 28067.000 | 0.959 |
| 65536 | 8 | 1000 | 1500 | 33926.333 | 28805.333 | 0.848 |
| 65536 | 64 | 1 | 3000 | 11110.833 | 10362.333 | 1.431 |
| 65536 | 64 | 1000 | 1000 | 39361.000 | 104073.500 | 1.330 |

The 65,536-byte global showed lower paired CPU costs for installation and
for one initialized eight-byte copy. One eight-byte copy into a 64-byte
global was effectively unchanged. The two 64-byte transfer workloads
regressed on paired ratios by 43.1% and 33.0%. The first 64-byte write
forces a full conversion, including for a fully initialized source.
Subsequent tracked writes use the existing slice path. The first of these
two rows also shows a reversal between paired and unpaired estimates.
Variation on this shared runner limits the precision of these numbers.
The measurements isolate runtime operations and do not establish an
end-to-end speedup, sustained throughput or native C parity.
