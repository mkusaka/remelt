# Floating-point CPU comparison

Run `python3 scripts/bench-float.py BASE_REMELT CURRENT_REMELT` with two
Remelt binaries, Clang, mold and Rust on PATH. The measurement below used
x86-64 Linux, Clang 19.1.7 at -O3 with contraction disabled and Ohm
1.100.0-18 at -O. The baseline is 75f0ced. The candidate includes direct
arithmetic, comparison and sign lowering. Both used `emit --opt`.
Clang compiled the same LLVM input as Remelt. C and Rust drivers use
matching arithmetic and separate, non-inlined guest calls. Fixed Rust
entries have exact constant fuel budgets.

Each iteration makes two calls. One case adds four ordered binary32
constants to a variable seed and multiplies a separate binary64 seed by
four ordered constants. The other negates a binary32 value and compares
two binary64 values with ordered less-than. Both use four million input
pairs per process. Each process gets a changing command-line seed and
generates the same deterministic sequence as its peers. A rolling
checksum consumes both results, including floating-point result bits.
All three programs must agree for every seed.

Reported times include driver work, checksum and process startup.
Compilation is excluded. The driver alternates execution order and
discards one warmup round, then measures nine rounds using child user
plus system CPU time. Values are CPU nanoseconds per pair, shown as
median (minimum to maximum).

| Case | Clang | Previous Rust | Direct Rust |
| --- | ---: | ---: | ---: |
| Sum and product | 8.47 (5.64–11.88) | 80.79 (53.78–99.45) | 10.84 (5.61–17.95) |
| Negation and less-than | 7.34 (5.00–31.81) | 29.77 (23.70–47.05) | 7.45 (4.50–12.17) |

The median speedups over the previous Rust were 7.45× and 3.99×.
The direct Rust medians were 1.28× and 1.02× the corresponding native
times. The native and direct ranges overlap on this shared host.
A separate run with byte-identical emitted Rust gave direct medians
of 9.13 and 7.98 versus native 10.31 and 7.49. These runs support the
improvement over the previous lowering on these inputs. They cannot
establish a consistent ordering against native code, throughput for
arbitrary vectors or performance with dynamically selected functions.
