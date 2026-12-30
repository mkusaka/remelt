# libjpeg-turbo integer transforms

Run [the differential test](../scripts/compat-jpeg.sh) on x86-64 Linux
with Clang, llvm-link and opt from LLVM 19, mold, Cargo and rustc.

```sh
scripts/compat-jpeg.sh --all
```

The script checks the SHA-256 of the libjpeg-turbo 3.1.1 GitHub source
archive. Set `JPEG_ARCHIVE` to use a local copy. Set `CLANG`, `LLVM_LINK`
and `OPT` for versioned LLVM commands. Individual modes are
`--interpret` (before and after optimization), `--whole` (generated Rust)
and `--opt` (generated Rust after optimization).

The client supplies separate build configuration headers for the
portable 8-bit paths and calls the unmodified `jpeg_fdct_islow` and
`jpeg_idct_islow` in `jfdctint.c` and `jidctint.c`. The native reference
uses Clang `-O2`. The LLVM path uses `-Os` by default (set `JPEG_OPT` to
select the optimization level), disables loop and SLP vectorization
and retains only code reachable from the two test entry points.

Each engine checks all 400 bytes of the buffer, including the unchanged
input and padding, and the output length on 192 cases.

- 96 forward transforms start from 8×8 sample blocks. The client
  subtracts 128 and returns all 64 scaled 32-bit coefficients. Cases
  include flat fields, a checkerboard, gradients, a single bright pixel
  at each position and 24 deterministic pseudorandom blocks.
- 96 inverse transforms start from 64 signed 16-bit coefficients.
  The client sets dequantization multipliers from one to four, a
  range-limit table and eight output row pointers. Cases include DC-only
  blocks, dense blocks, each coefficient in isolation and 24 deterministic
  pseudorandom blocks. The test compares every output sample.

The native harness also checks that a neutral gray input transforms to
zero and an all-zero coefficient block gives neutral gray. This test
covers the accurate integer 8×8 kernels. It omits SIMD, other precisions,
scaled transforms, entropy coding and complete image files.
