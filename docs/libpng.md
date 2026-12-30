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
