# Fuzz corpus extension

The new positive seeds exercise three paths through parser validation and
Rust generation. Each is a complete LLVM assembly module.

| Seed | Path |
| --- | --- |
| [vector.ll](../fuzz/seeds/vector.ll) | Unaligned vector load, splat from a poison seed, unsigned saturating subtraction, store and extraction |
| [aggregate.ll](../fuzz/seeds/aggregate.ll) | Signed multiply by minus one, overflow pair extraction and field replacement |
| [indirect.ll](../fuzz/seeds/indirect.ll) | Selection and invocation of two matching function pointers |

## Reproduction

Use a temporary source snapshot and the [local instrumentation flags](ci.md)
with Ohm and mold. Build the normal CLI separately without instrumentation.
Run these checks with the CLI and LLVM tools on PATH, then use a fresh copy
of the seed directory as the only writable fuzz corpus.

```bash
set -eu
for ir in fuzz/seeds/*.ll; do
    llvm-as "$ir" -o /dev/null
    remelt check "$ir"
done
cp -R fuzz/seeds corpus
"$driver" corpus -seed=176 -runs=100000 -max_len=16384 -timeout=10
"$driver" corpus -seed=177 -runs=1000000 -max_len=16384 -timeout=10
```

The fuzz harness accepts UTF-8 input, parses it and generates Rust for
successful parses. It does not run the emitted program or check equivalence.
Coverage counters depend on compiler instrumentation and the source revision.

## Local results on 2026-12-29

On x86-64 Linux, all nine seeds (2,469 bytes) passed both LLVM 19.1.7
`llvm-as` and the isolated snapshot's `remelt check`. The interpreter
returned zero for signed negation of the minimum i64 with the overflow
guard, and 7 and 9 for the two callback selections with input 8.

A separate `--opt` code generation probe compiled all three new seeds
with Rust 2024, warnings denied and mold. Sixteen generated calls matched
the expected results. Five checked signed negation with overflow mapped
to zero. Six checked both wrapping callbacks at 0, 8 and the maximum u32.
Five checked saturating subtraction of 0, 1, 8, 300 and 65,535 from the
four-lane block [0, 1, 300, 65,535], including buffer copy-back.

The pre-atomic snapshot used fresh build directories and an offline cache
with Ohm 1.100.0-18, mold 2.37.1 and libfuzzer-sys 0.4.13. With seed 176
the instrumented target completed 100,000 executions in nine seconds
without a reported crash or timeout. Coverage counters rose from 1,514 to
2,115 and the working corpus grew from nine to 631 entries. The final
reported mutation length limit was 435 bytes despite the 16 KiB maximum.
The generated corpus stayed outside the repository.

A second run with seed 177 reused the accumulated corpus and completed
1,000,000 executions in 125 seconds without a reported crash or timeout.
It ended at 2,277 counters, 989 corpus entries and a reported mutation
length limit of 1,568 bytes. Neither run covered the later atomic lowering
or dynamic record projection changes.
