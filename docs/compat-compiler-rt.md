# LLVM compiler-rt parity check

Run `bash scripts/compat-compiler-rt.sh` on Linux with Clang, rustc, mold,
the Cargo frontend, curl and sha256sum. Set `BUILTINS_DIR` to a local
compiler-rt builtins directory for an offline run. The script verifies the
SHA-256 digests of [paritysi2.c](https://github.com/llvm/llvm-project/blob/llvmorg-19.1.7/compiler-rt/lib/builtins/paritysi2.c)
and its four project headers before compilation in both modes. All upstream
files stay in a temporary directory.

The oracle is the low bit of Rust's population count. It checks parity without
duplicating the algorithm in the C source. For each integer from zero through
65,535, the harness exercises that pattern, its 32-bit complement, and its
wrapping product with 2,654,435,761. This covers both signs and wide bit
patterns but leaves most of the 32-bit input space untested. The count includes
repeated patterns.

On Linux x86-64, Clang 19 compiled the unmodified LLVM 19.1.7 source at
`-O0`, `-O1`, `-O2`, `-O3`, `-Os` and `-Oz`. Each module passed with default
translation and with `--opt`, using 1,000 fuel units per call. All 12 runs
passed 196,608 checks each, or 2,359,296 checks in total. This experiment
covers one integer builtin in generated Rust, with no external ABI calls.
