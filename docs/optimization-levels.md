# Optimization-level compatibility

This local x86-64 Linux check used Debian Clang and LLVM 19.1.7, Ohm
1.100.0-18 and mold 2.37.1. The temporary checkout contained digest-checked
copies of [LZ4 v1.10.0](lz4-roundtrip.md) and [jsmn](jsmn.md).
The checks used the upstream sources unchanged, including default
vectorization behavior. The jsmn header was also compiled by itself as
a C translation unit. The adapter column uses the additional buffer
entry point from [compat-jsmn.sh](../scripts/compat-jsmn.sh).

## Complete modules

Each table cell gives the number of defined functions. A passing cell
requires both `llvm-as` and `remelt check` on the same unmodified Clang
output. These checks do not compile the generated Rust or run every
function. To reproduce with the files and adapter in one directory, put
the selected LLVM tools and a locally built Remelt CLI on PATH.

```bash
for level in 0 1 2 3 s z; do
    for src in lz4.c jsmn.h wrapper.c; do
        ir="$src.$level.ll"
        clang -x c "-O$level" -S -emit-llvm "$src" -o "$ir"
        llvm-as "$ir" -o /dev/null
        remelt check "$ir"
    done
done
```

| Clang | LZ4 | jsmn header | jsmn with adapter |
| --- | ---: | ---: | ---: |
| -O0 | 69 | 6 | 7 |
| -O1 | 53 | 2 | 3 |
| -O2 | 53 | 2 | 3 |
| -O3 | 52 | 2 | 3 |
| -Os | 54 | 2 | 3 |
| -Oz | 55 | 2 | 3 |

## LZ4 findings

The first -O0 check rejected line 10,315 while collecting the 1,025th
block of `LZ4_compress_fast_extState`. The function has 1,524 blocks,
including its implicit entry. The largest definition,
`LZ4_compress_fast_extState_fastReset`, has 2,340. A subsequent run
with the larger block and module budgets accepted the 69 definitions.

At -O1 the first failure in `LZ4_compress_fast_extState` was a scalar
`select` on line 312 whose true operand was `i32 undef`. Refining the
undefined operand to zero permitted translation of all 53 definitions.
The unwrapped -O1 module emitted 1,083,690 bytes of Rust in this snapshot.

## Native replays

The jsmn default configuration passed its 16 native tests. The recording
adapter captured 92 parser calls. At all six Clang levels, both ordinary
and optimized interpretation matched each return value and complete
buffer, including parser state and token bytes. The 1,104 comparisons
repeat the same 92 native inputs across 12 configurations. See the
[compiled jsmn experiment](jsmn.md) for other preprocessor settings.

For LZ4, the two buffer adapters from the [round-trip
experiment](lz4-roundtrip.md) were appended to a separate copy of each
complete LLVM module. No definitions were removed. Each augmented module
passed LLVM assembly. Both interpreter modes matched the same native -O2
oracle on all 57 inputs at all six Clang levels, for 684 round trips.
The comparisons checked compressed size and contents, preserved source
bytes, decoded length and recovered bytes. Optimized interpretation used
slot promotion followed by constant folding. These results cover the
tested calls. They do not establish behavior for arbitrary inputs or
compilation of the entire matrix to native Rust.
