# Translation cost

Run `bash scripts/translation.sh` on Linux with Python 3.9+, mold and a Rust
toolchain. For the local experiment the Cargo and rustc binaries came from
Ohm 1.100.0-18. The script builds Remelt in release mode before measurement.
Set `RUSTFLAGS="-C link-arg=-fuse-ld=mold"` to select mold for that build.
The script creates all input locally and removes the temporary files on exit.

The synthetic input has 32 functions. Each contains twelve integer operations
with distinct constants, a signed comparison, a branch, two alternatives and
a PHI at the join. Together they account for 128 blocks, 640 instructions and
18,207 bytes of LLVM text. All functions qualify for the acyclic scalar path. The initial implementation
also emitted a general dispatcher to support buffer entry points. The revised
implementation shares one acyclic lowering across both public APIs when every
function qualifies.

## Before simplification

| Stage | Median elapsed | Highest RSS | Output size |
| --- | ---: | ---: | ---: |
| Release Remelt, input to optimized Rust source | 5.03 ms | 10,496 KiB | 93,881 bytes |
| rustc -O, generated Rust to rlib | 4,219.24 ms | 202,336 KiB | 580,062 bytes |

Each row summarizes three fresh processes on Linux x86-64. Elapsed time covers
process startup through exit, including reading input and writing output.
The driver uses a monotonic clock and the per-process peak RSS reported by
Linux wait4. Each output is deleted before the next sample. The compilation
stage includes rustc optimization and archive generation. It excludes linking
an application and executing the result.

## After simplification

We repeated the same script three times. Each row gives the median of three
fresh processes for each stage and the highest observed RSS for each stage.

| Run | Remelt elapsed | Remelt RSS | rustc elapsed | rustc RSS |
| --- | ---: | ---: | ---: | ---: |
| 1 | 44.17 ms | 10,368 KiB | 856.83 ms | 141,408 KiB |
| 2 | 4.50 ms | 10,496 KiB | 1,535.30 ms | 141,408 KiB |
| 3 | 4.96 ms | 10,496 KiB | 2,557.19 ms | 141,344 KiB |

All three runs produced 48,239 bytes of Rust source and an 89,790-byte rlib.
Removing the duplicate dispatcher reduced source size by 48.6% and archive
size by 84.5%. The highest observed rustc RSS fell by 30.1%. Every rustc
median was below the baseline, but elapsed times varied considerably. The
first translator median of 44.17 ms illustrates how sensitive these short
measurements are to host load. The experiment cannot establish a change in
Remelt's own execution speed.

These figures include scheduler noise and filesystem cache effects. They
describe one small, branch-heavy input and do not predict scaling on larger
programs, loops, recursion or memory-heavy functions. For native execution
timings, see the [musl experiment](compat.md).
