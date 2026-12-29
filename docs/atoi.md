# Decimal parsing experiment

Run `bash scripts/compat-atoi.sh` on Linux with Clang 19, mold and Rust.
The script verifies the digests of unmodified [musl atoi.c](https://github.com/ifduyue/musl/blob/0784374d561435f7c787a555aeab8ede699ed298/src/stdlib/atoi.c)
and the matching include/ctype.h. For offline use set MUSL_ATOI_DIR to
a directory with both files. The other headers come from the system.
The C11 build uses the upstream character predicates and disables builtins.

For each optimization level (0, 1, 2, 3, s, z) compile the very same LLVM
assembly into a native executable and two generated libraries. Compare both
sides against the integers used to generate the decimal strings. The Rust
driver also checks that the bytes including the NUL terminator are unchanged.

- All 65,536 signed 16-bit values with varying whitespace, signs, zero
  padding and a nonnumeric suffix.
- The two signed 32-bit extrema and six strings without a conversion.
- No out-of-range decimal conversion, which would have undefined behavior.

The Clang 19.1.7 and Ohm run matched 393,264 native results and 786,528
generated results. This covers one parser with a byte buffer API. It does
not exercise locale-dependent parsing or the full standard library.
