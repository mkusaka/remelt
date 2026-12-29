# Binary search and string spans

`bash scripts/compat-search.sh` checks two more musl functions from
revision `0784374d561435f7c787a555aeab8ede699ed298`.
The [harness](../scripts/compat-search.sh) fetches
[bsearch.c](https://github.com/ifduyue/musl/blob/0784374d561435f7c787a555aeab8ede699ed298/src/stdlib/bsearch.c)
and [strspn.c](https://github.com/ifduyue/musl/blob/0784374d561435f7c787a555aeab8ede699ed298/src/string/strspn.c),
or reads them from a local source tree selected by `MUSL_ROOT`.
Both paths require the same SHA-256 digests. No upstream sources are
checked in.

The Linux driver includes the original C files with a comparator and two
wrappers. Clang uses `-D__NO_INLINE__` to suppress glibc's own inline
definition of bsearch and `-fno-builtin` to preserve library calls.
Keeping the comparator externally visible supplies a compatible local
callback target even if Clang inlines every call from the wrapper.
Making it static initially left optimized modules with an indirect call
inside bsearch and no matching local target. Remelt rejected those modules.

The native driver links the same LLVM input that passes through Remelt.
The translated driver calls `run_with_buffer` with 100,000 fuel units and
checks the full buffer remains unchanged. Every return value must match
both the native output and an independent Rust oracle.

* Binary search uses 12 lengths between zero and 128, with every possible
  byte key and a sorted prefix of the even byte values. The wrapper
  returns the found index or -1, checked by a linear search.
* String spans cover all 255 nonzero starting bytes, ten lengths from
  zero to 63, and four accept sets including an empty set, a singleton
  and a repeated byte. The longer sets exercise bit-set construction and
  a non-member in the middle of the string. Rust counts matching prefix
  bytes by direct membership tests.

The six Clang levels are `-O0`, `-O1`, `-O2`, `-O3`, `-Os` and `-Oz`.
Each default and optimized emission checks 3,072 searches and 10,200
string spans. The full matrix requires 159,264 agreements. Coverage
excludes host callbacks, unsorted input and unterminated byte sequences.

## Timing

`bash scripts/compat-search.sh --bench` first repeats both translation
modes at `-O2`. It then builds a second module adding a batch wrapper and
times successful and unsuccessful searches of 128 bytes with every byte
key. Single mode passes one key per call. Batch mode makes one call per
256 keys. The generated path includes checked guest memory, fuel,
private buffer creation and copy-back. Each native sample has 4,096
sweeps and each translated sample has 64. The harness compares normalized
checksums against the sum of all positions minus 128 misses per sweep.
It alternates process order and collects nine elapsed-time samples per
configuration. The two clock readings exclude process startup.
