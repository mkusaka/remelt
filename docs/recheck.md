# Performance recheck after heap support and dominance validation

The local run used Linux x86-64, Clang 19.1.7, Ohm 1.100.0-18 and mold.
One-minute host load averaged roughly 19–20, with nine processors reported
by nproc. Other builds were active. These measurements describe a contended
host and do not set release thresholds.

## Execution

Five invocations of `bash scripts/compat.sh --bench` used the same translator
binary. Each row reports medians of seven samples of 20,001 calls to the musl
calendar wrapper. The native and generated checksums agreed throughout.

| Run | Native ns/call | Generated ns/call | Generated / native |
| --- | ---: | ---: | ---: |
| 1 | 5.85 | 9.91 | 1.70x |
| 2 | 3.81 | 45.26 | 11.86x |
| 3 | 5.46 | 16.90 | 3.09x |
| 4 | 5.00 | 8.94 | 1.79x |
| 5 | 5.06 | 6.17 | 1.22x |

The median paired ratio was 1.79x versus [2.03x previously](compat.md).
The range widened considerably. An earlier pair measured 2.05x before a parser
edit triggered a rebuild and is reported separately. There is no clear
median execution regression or reliable evidence of a speedup. The wrapper
exercises a scalar path, so these results say little about allocation speed.

## Translation

One `bash scripts/translation.sh` run used the [same 640-instruction input](performance.md)
and three fresh processes per stage. Remelt took a median 7.51 ms and peaked
at 10,496 KiB RSS. rustc took a median 1,742.93 ms and peaked at 156,600 KiB.
Both elapsed times fall inside the earlier ranges. Peak rustc RSS rose 10.7%.

Output size regressed relative to the previous simplified backend. Generated
source grew from 48,239 to 57,081 bytes (+18.3%) and the rlib from 89,790 to
140,800 bytes (+56.8%). The larger shared runtime is one possible contributor.
Measure which helpers each emitted module actually needs before changing
emission. This comparison does not isolate individual changes.

## Omitting unused guest memory

A follow-up change emits only the arithmetic helpers for modules using either
the straight-line scalar backend or exclusively acyclic scalar functions.
For the latter, the buffer entry point preserves the first virtual pointer
and both byte charges. Its functions have no load or store operations, so the
entry point can leave the caller's bytes in place. Mixed modules and modules
with globals retain the full runtime.

| Artifact | Before | After | Reduction |
| --- | ---: | ---: | ---: |
| Scalar `affine` source, multiply by 5 then add 11 | 16,967 bytes | 1,152 bytes | 93.2% |
| Synthetic 32-function source | 57,081 bytes | 40,486 bytes | 29.1% |
| Synthetic optimized rlib | 140,800 bytes | 74,834 bytes | 46.9% |
| Highest rustc RSS | 156,600 KiB | 130,272 KiB | 16.8% |

The repeat of `bash scripts/translation.sh` measured 48.72 ms for Remelt and
6,188.40 ms for rustc. Both were slower during concurrent test builds, with
one-minute load reaching 27. The artifact size reduction is reproducible from
the same source and toolchain. The timings do not establish a compilation
speedup. The translator's highest RSS remained 10,496 KiB.

### Validation of the reduced output

The Ohm test run passed 94 tests, with the opt-in timing benchmark ignored.
The additional code-generation test passed separately and checks both
register-only paths, including checked arithmetic fallbacks. A standalone
buffer probe confirmed the first virtual address, unchanged bytes, exact
fuel boundary and precedence of length and memory errors.

After reducing the embedded runtime, `bash scripts/prove-generated.sh`
passed all three generated-code harnesses with Kani 0.69.0 and CBMC 6.11.0.

| Harness | Failed / total checks | Unreachable |
| --- | ---: | ---: |
| `selected_edge_has_exact_cost` | 0 / 212 | 1 |
| `simultaneous_swap` | 0 / 2,285 | 82 |
| `promoted_byte_matches_specification` | 0 / 356 | 7 |

Kani reported unsupported constructs in the compiled units, including caller
locations and foreign functions. The three harnesses completed successfully
with no reachable failures. These results apply only to the specific emitted
programs and the [documented bounds](ci.md). They do not prove arbitrary
module equivalence or buffer semantics.
