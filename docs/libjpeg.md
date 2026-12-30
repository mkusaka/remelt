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
portable 8-bit paths. It calls the unmodified accurate integer kernels in
`jfdctint.c` and `jidctint.c`, the fast integer kernels in `jfdctfst.c` and
`jidctfst.c`, and the reduced inverse kernels in `jidctred.c`. The native reference
uses Clang `-O2`. The LLVM path uses `-Os` by default (set `JPEG_OPT` to
select the optimization level), disables loop and SLP vectorization
and retains only code reachable from the two test entry points.

Each engine checks all 400 bytes of the buffer, including the unchanged
input and padding, and the output length on 672 cases.

- The accurate and fast forward transforms each start from 96 8×8 sample blocks. The client
  subtracts 128 and returns all 64 scaled 32-bit coefficients. Cases
  include flat fields, a checkerboard, gradients, a single bright pixel
  at each position and 24 deterministic pseudorandom blocks.
- Each of five inverse transforms runs 96 cases of 64 signed 16-bit
  coefficients. The client sets synthetic multipliers from one to four
  (shifted by `IFAST_SCALE_BITS` for the fast kernel), a range-limit table
  and output row pointers. The accurate and fast transforms output 8×8
  blocks. The reduced kernels output 4×4, 2×2 and 1×1 blocks.
  Cases include DC-only
  blocks, dense blocks, each coefficient in isolation and 24 deterministic
  pseudorandom blocks. The test compares every output sample.

Set `JPEG_ALL_SCALES=1` to exercise the remaining integer inverse sizes
from 1×1 through 16×16. This adds 12 kernels and 1,152 cases for a total
of 1,824 comparisons per engine. The client passes contiguous output rows
of the selected width and checks the bytes following the last sample.

The native harness also checks that a neutral gray input transforms to
zero and an all-zero coefficient block gives neutral gray. The test omits
SIMD, other precisions, quantization table preparation, entropy coding
and complete image files.
