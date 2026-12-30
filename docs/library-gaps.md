# Translation limits in zlib and LZ4

This Linux x86-64 experiment used Debian Clang 19.1.7, the Ohm 1.100.0-18
toolchain and mold 2.37.1. Use these unmodified upstream files in a separate
working directory. The local copies matched the Git blob identifiers supplied
by GitHub.

- [zlib v1.3.1](https://github.com/madler/zlib/tree/v1.3.1) in `zlib/` with
  `adler32.c`, `zutil.h`, `zlib.h`, `zconf.h` and `gzguts.h`.
  The C file's blob ID was `04b81d29bad1691878648d7ae1680726abd905e4`.
- [LZ4 v1.10.0](https://github.com/lz4/lz4/tree/v1.10.0/lib) with
  `lib/lz4.c` and `lib/lz4.h` placed together in `lz4/`.
  The C file's blob ID was `a2f7abee19fb9a5c768f2a6c266acf5b571f0855`.

Build the translator with `cargo build --locked --offline --bin remelt`
and put the resulting binary on PATH. Run the following in the working
directory with ordinary Linux C development headers installed.

```bash
for src in zlib/adler32.c lz4/lz4.c; do
    for level in 0 2 s; do
        ir="$src.$level.ll"
        clang "-O$level" -S -emit-llvm "$src" -o "$ir"
        remelt check "$ir"
    done
done
```

| Input | Clang | LLVM definitions | Latest whole-module check |
| --- | --- | ---: | --- |
| adler32.c | -O0 | 5 | Accepted |
| adler32.c | -O2 | 4 | Accepted |
| adler32.c | -Os | 5 | Accepted |
| lz4.c | -O0 | 69 | Line 10315, 1,025th block exceeds limit |
| lz4.c | -O2 | 53 | Accepted with lane lowering |
| lz4.c | -Os | 54 | Accepted with lane lowering |

The first zlib -O2 run rejected a PHI containing `poison` on line 67.
After adding shadow flags to track explicit poison through PHI edges, the
same module passed. Ordinary consumers trap eagerly, so arbitrary propagation
of LLVM poison is still outside the supported subset.

The initial LZ4 run rejected a named aggregate definition on line 6.
The next run stopped at the private constant version string on line 14
at -O0 and line 9 at -O2 and -Os. With read-only global arrays enabled,
all three modules progressed beyond that string.

- At -O0 the next global initializes a named union with an integer member.
  The initial parser accepted only arrays. A probe using the original
  declarations now reads the union member as 1. The earlier full unit check
  stopped at the 1,025th block of LZ4_compress_fast_extState before type
  resolution. The new [six-level matrix](optimization-levels.md) passes
  the complete unit with the revised graph and line limits.
- At -O2 and -Os, the first rejection occurred on the 513th block of
  `LZ4_compress_fast_continue`. Counting the implicit entry block, that
  function contains 549 blocks at -O2 and 515 at -Os. Both exceed the
  original frontend limit of 512 blocks per function. With immediate
  dominators and a 1,024-block budget, both modules reached layout
  resolution. The next unsupported field was a nested array. After adding
  nested layouts, both hit a pointer-to-integer cast on line 46. Encoding
  a guest ID as a native address would not preserve address arithmetic.

After extending guest token casts, pointer comparisons and unsigned
saturation, both -O2 and -Os with `-fno-vectorize -fno-slp-vectorize`
translated the full LLVM assembly to Rust. After [vector lowering](vectors.md), both default
configurations also passed the frontend. Guest addresses have their own representation and
ordering across separate allocations remains unsupported.

These diagnostics identify only the first stop. Other unsupported constructs
may remain. Upstream sources were unchanged across these trials.

## Read-only global probe

A separate LLVM module used two private four-byte arrays holding ABCD and WXYZ.
The interpreter and both generated modes read the second byte of the second
array as 88. Generated code also rejected a store into that array, copied the
first array into a caller buffer and called the reader from that same frame.
The reader used exactly 11 fuel units, eight for installation and three for
GEP, load and return. Ten units correctly produced a fuel error. The combined
buffer and nested-call check passed with 26 units. Both generated modes were
compiled with warnings denied and unsafe code forbidden.

## Reproducing the zlib differential check

Run `bash scripts/compat-zlib.sh` with Clang, mold and the selected Rust
toolchain on PATH. The script uses the exact v1.3.1 revision
`51b7f2abdade71cd9bb0e7a373ef2610ec6f9daf` and validates SHA-256 digests
for all five files. Set `ZLIB_DIR` to the directory containing those files
to run offline. Otherwise the script retrieves the files over HTTPS into a
temporary directory. It builds the translator with a locked, offline build.

Pass one or more optimization levels to test a subset. For example,
`bash scripts/compat-zlib.sh -O1 -Os` runs both selected levels with and
without Remelt optimization. The script accepts `0`, `1`, `2`, `3`, `s`
and `z` with an optional `-O` prefix. A failed translation stops the run.

The script compares generated Rust with both native Clang output and an
independent Rust implementation that updates the two Adler sums modulo
65,521 after every byte. It checks that the entire input buffer stays unchanged,
including bytes beyond the selected prefix. A separate negative test confirmed
that invalid source digests and unrecognized optimization levels fail.

The initial script run passed 88 cases across -O0, -O1, -Os and -Oz,
with 11 input lengths per mode at each level.
After the PHI change, the default run passed all 132 cases across all six
Clang levels, including -O2 and -O3, in both Remelt modes.

## Initial wrapper experiment

A separate test translation unit made the byte buffer the first argument
without editing upstream source.

```c
#include "zlib/adler32.c"
unsigned long probe(const unsigned char *p, unsigned long n) {
    return adler32_z(1, p, n);
}
```

Compile this wrapper with the same LLVM emission flags at -O0 and -Os. Use
`remelt emit probe.ll --opt -o probe.rs` and compile the Rust driver with
`rustc --edition=2024 -C link-arg=-fuse-ld=mold -Dwarnings`. The native
oracle compiles the wrapper and C driver with `clang -O2 -fuse-ld=mold`.

Both drivers used 11,105 bytes with byte i equal to (29i + 5) modulo 256.
The Rust driver passed the entire array to
`run_with_buffer("probe", &mut buf, &[n], 50_000_000)` and compared the
returned checksum to the native result. The tested prefix lengths were
0, 1, 2, 15, 16, 17, 5551, 5552, 5553, 11104 and 11105. All 22 comparisons
matched. For example, length 5552 returned 3537227023 in both builds.

This exercises a checksum routine through a wrapper. It does not cover the
zlib compression pipeline, the entire Adler API or LZ4 execution.

For the separate linked-module experiments, see [zlib compression and expansion](zlib-roundtrip.md).
