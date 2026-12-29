# Cross-crate specialization of small entry points

The [initial assembly inspection](post-vector-performance.md#isolating-the-entry-path)
found that a literal name still required runtime lookup. Even the fixed-arity
entry called an out-of-line block evaluator with a slice and a fuel pointer.
This matters in short, repeated calls to the same function.

The mixed backend now separates the generic fallback from the dynamic
entry wrapper. Register-only and mixed wrappers carry an inline hint.
Small straight-line modules also hint their dynamic match. For modules
with at most four functions, the branch backend requests inlining of the
name match. It makes the same request for acyclic bodies up to 16 blocks
and 96 lowered instructions. Cyclic bodies retain the ordinary call.
These limits bound duplication per call site. They are initial engineering
choices, without a claim that they are optimal.

## Experiment

Run `bash scripts/compat.sh --bench-direct` as described in the initial
inspection. Separate copies of the same source tree were used before
and after the changes. The measured two-function module falls within the
final four-function limit. All 27 checksums agreed in each run.

| Version | Native CPU ns/call | Dynamic CPU ns/call | Fixed CPU ns/call |
| --- | ---: | ---: | ---: |
| Baseline | 14.64 | 30.00 | 19.90 |
| Inline wrappers and body only | 36.51 | 81.47 | 121.53 |
| Also inline signed conversion | 16.18 | 14.20 | 22.37 |

These are nine-round medians on a heavily shared Linux x86-64 host with
Clang 19.1.7, Ohm 1.100.0-18 and mold. Whole-process CPU time includes
startup. The changing native baseline and overlapping ranges make an exact
speedup estimate unreliable.

The first attempt exposed 13 call instructions to the signed conversion
helper in the compiled fixed consumer. Allowing the compiler to inline
that helper brought the constant widths into view. The mask helper
already disappeared in this experiment and did not need a new hint.

For a second check, use the generated year wrapper from the benchmark and
compile this independent consumer with `rustc --edition=2024 -O --crate-type=lib
--emit=asm --extern emitted=libemitted.rlib check.rs`.

```rust
#![forbid(unsafe_code)]
pub fn named(x: u64) -> u64 {
    emitted::run("year_probe", &[x], 1000).unwrap()
}
pub fn fixed(x: u64) -> u64 {
    emitted::entry_1(&[x], 1000).unwrap()
}
```

Before the change, the named wrapper called `run` and the fixed one called
`dag1`. Afterward, rustc emitted one body without calls and made the named
symbol an alias of the fixed one. Both still follow the same fuel contract.
Runtime-selected names, argument errors and low budgets are exercised by
[the entry tests](../tests/entries.rs).

The optimized rlib grew from 191,270 to 254,950 bytes in this probe,
including compiler metadata. This is not a measurement of linked executable
size. Keep these hints bounded and recheck consumer size before extending
them to larger modules.
