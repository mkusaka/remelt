# libpng scanline and header primitives

Run [the differential test](../scripts/compat-libpng.sh) on x86-64 Linux
using Clang, llvm-link and opt from LLVM 19, mold, Cargo and rustc.

```sh
scripts/compat-libpng.sh --interpret
scripts/compat-libpng.sh --whole
scripts/compat-libpng.sh --opt
```

The script checks the libpng 1.6.55 and zlib 1.3.1 release archive digests.
Set `LIBPNG_ARCHIVE` and `ZLIB_ARCHIVE` for local GitHub source archives.
Use `CLANG`, `LLVM_LINK` and `OPT` for versioned LLVM commands.

The test compiles the original `png.c` and `pngrutil.c` at `-O2` with the
upstream prebuilt configuration and the zlib headers. A client sets the
pixel depth and row dimensions for libpng's internal `png_read_filter_row`.
The library initializes its own filter dispatch table. LLVM internalization
and global dead code elimination keep the client and the four exported
read primitives. A separate native build uses the original C with linker
section garbage collection.

Each run compares 2,388 cases.

- 810 scanlines cover None, Sub, Up, Average and Paeth, including both
  Paeth implementations. The matrix uses nine pixel depths from 1 to 64
  bits, six widths from 1 to 65 pixels, and three byte patterns. The test
  checks every output byte and the preceding row, which must stay intact.
- 810 `png_sig_cmp` calls cover a correct signature and each possible
  single-byte mismatch position, varying start and length. The test
  compares the sign because C leaves the magnitude implementation-specific.
- 768 integer reads cover unsigned 16-bit, unsigned 32-bit and signed
  32-bit big-endian inputs, including zero, the high bit and all ones.

Interpreter mode repeats the matrix with and without optimization. The
other modes run generated Rust. This scope excludes full image decoding.
Even the in-memory image API retains error handling and file I/O paths
that reference `stderr`, `setjmp` and `longjmp` in this build.

## Reading PNG images from memory

[The read client](../scripts/compat-libpng-read.sh) uses a separate,
read-only configuration. It needs GNU Make, awk and Python 3 with zlib
in addition to the tools above. Both scripts accept `--all` to run all
four comparisons using one build of their C inputs.

```sh
scripts/compat-libpng-read.sh --interpret
scripts/compat-libpng-read.sh --whole
scripts/compat-libpng-read.sh --opt
```

The upstream `scripts/pnglibconf.mak` generates a configuration without
stdio, setjmp, floating-point APIs and arithmetic, writing or read
transformations. The documented `PNG_ABORT` hook selects a compiler trap.
The build uses `-O2` on unchanged libpng and zlib sources, including the
relative error-message table in `png.c`. The `pngrutil.c` unit uses
`-fno-vectorize` to avoid comparing addresses across allocations in
vector loop alias checks.

Set `LIBPNG_PROFILE=small` to reduce the generated source size. This
variant disables built-in ancillary chunk readers, progressive reading
and quantization. It retains the application's unknown-chunk callback
and uses the same 90 images and checks as the default read build.

When memory is tight, set `REMELT_LOW_MEMORY=1` with Ohm and mold on
Linux. The [shared comparison helper](../scripts/compare-guest.sh) uses
unstable Rust options to compile generated code and link it in separate
processes, with one backend job and a single linker thread. Panics abort
the probe. The input, fuel and comparison checks are unchanged. This
option applies to generated Rust only and can be combined with either
libpng profile.

The client installs an in-memory reader, an unknown-chunk callback and a
row status callback. It reads the header, all passes and the end of each
image before releasing the decoder. Every image contains one custom
ancillary chunk and two IDAT chunks. The 90 images cover all 15 legal
combinations of PNG color type and bit depth at three sizes, both with
and without Adam7 interlacing.

| Sample format | Bits per sample |
| --- | --- |
| Grayscale | 1, 2, 4, 8, 16 |
| Indexed with PLTE | 1, 2, 4, 8 |
| RGB, grayscale with alpha, RGBA | 8, 16 |

The generator packs sub-byte samples, gathers rows in pass order and
applies all five PNG row filters across the corpus. The native oracle
uses the linked C bitcode before internalization and dead code elimination.
The test checks the decoded bytes against the original samples and native
output, verifies callback counts for nonempty passes and checks that input
and trailing bytes stay untouched. Indexed images retain their original
packed indices. Palette expansion, color conversion and error recovery
are outside this comparison.

Local Clang 19 testing of the small profile matched all 90 images in
both interpreter configurations and both generated configurations.
For the baseline generated probe, the compiler was killed at the archive
step. The local run used llvm-ar to package its 59 completed object files
and metadata, then linked the comparison client. The optimized generated
probe completed with separate compilation and linking. This evidence is
specific to the small profile and does not establish that an uninterrupted
default build fits the same memory budget.
