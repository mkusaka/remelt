# Compatibility experiment with musl

Run `bash scripts/compat.sh` on Linux with Clang, mold, rustc, the Cargo
frontend, curl and sha256sum. Local runs use the Ohm toolchain on PATH.
An offline run can set `MUSL_SOURCE` to the exact upstream C file.
The script uses the same SHA-256 check on both paths.

The probe includes [musl v1.2.5's year conversion function](https://github.com/ifduyue/musl/blob/0784374d561435f7c787a555aeab8ede699ed298/src/time/__year_to_secs.c)
without editing it. A separate wrapper supplies an address for the leap-year
flag and adds the flag to the result. A second invocation passes a null pointer.
The seconds value is a multiple of 86,400, so adding zero or one lets the
comparison check the output flag as well as the returned time.

For each year offset from -10,000 through 10,000 relative to 1900, the script
compares both outputs to native Clang -O2 execution. The range exercises
negative remainders, ordinary leap years, century exceptions, the Gregorian
400-year cycle and the fast path for years near the Unix epoch. Native C and
generated Rust run in separate processes. The script leaves no upstream
sources, generated files or native binaries in the repository.

This experiment covers one function, its wrapper and the tested input range.
It does not establish compatibility with the rest of musl, extreme integer
arguments, other targets or the complete C ABI.

## Results

On Linux x86-64 with Debian Clang 19.1.7, Ohm 1.100.0-18 and mold, all
12 combinations matched the reference. The first run had exposed missing
support for LLVM lifetime markers in the size-optimized wrapper. After the
frontend accepted validated markers under its defined-execution contract, the
same unmodified source passed at both size optimization levels.

| Clang flags | Default | Remelt `--opt` |
| --- | ---: | ---: |
| `-O0` | 20,001 pairs | 20,001 pairs |
| `-O1` | 20,001 pairs | 20,001 pairs |
| `-O2` | 20,001 pairs | 20,001 pairs |
| `-O3` | 20,001 pairs | 20,001 pairs |
| `-Os` | 20,001 pairs | 20,001 pairs |
| `-Oz` | 20,001 pairs | 20,001 pairs |

## Timing experiment

Run `bash scripts/compat.sh --bench` for the non-null wrapper only. It compares
a separately compiled native function with a call through the generated
library's public entry point. Both start with Clang -O2. The translated path
uses Remelt --opt and rustc -O. Each variant reports the median of seven
20,001-call samples and the script checks that all unsigned sums agree.

| Experiment | Native ns/call | Generated ns/call | Ratio |
| --- | ---: | ---: | ---: |
| General dispatcher | 5.28 | 262.70 | 49.8x |
| Forward-only prototype with direct comparisons and wrapping arithmetic | 5.08 | 78.69 | 15.5x |
| Topologically ordered DAG with additional direct integer lowering | 3.82 | 10.06 | 2.63x |

The prototype required blocks to appear in forward order. The retained emitter
orders eligible acyclic graphs itself and handles PHI assignments on incoming
edges. The generated call still includes name lookup and fuel checks. It avoids
allocating a guest frame for the optimized scalar wrapper. The implementation
also lowers positive constant signed divisors, in-range immediate shifts and
integer casts directly. Signed minimum divided by minus one, zero divisors and
invalid shift counts stay on the checked path.

The short measurements are sensitive to scheduling and CPU frequency. The
native baseline varied between runs. Treat these numbers as evidence for this
particular kernel, with no independent attribution to individual changes.
The benchmark times the non-null wrapper after Clang inlining. The full
compatibility matrix separately checks the memory-using function.
