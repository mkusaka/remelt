# Nonnegative integer conversions

LLVM 19 with the default O2 pipeline transformed the following input
into `uitofp nneg i32 %masked to double` after the same mask.

```llvm
define double @bounded(i32 %x) {
  %masked = and i32 %x, 65535
  %result = sitofp i32 %masked to double
  ret double %result
}
```

The flag promises a clear source sign bit. For a width of w bits the
unsigned and signed values then coincide in the interval from zero through
2^(w-1) - 1. Conversion uses the existing unsigned implementation, with
one rounding directly to the destination precision. A violated promise
falls outside the [defined-input contract](frontend.md). The parser does
not accept the flag on `sitofp` or accept a duplicate flag.

## LLVM reference check

An x86-64 LLVM 19 MCJIT comparison ran three separate functions for each
width pair. They used `sitofp`, `uitofp nneg` and plain `uitofp`, returning
the result bitcast to an integer. Each function matched an independent
integer rounding calculation on every checked input.

| Source | Destination | Boundary cases | Additional samples |
| --- | --- | ---: | ---: |
| i32 | float | 993 | 100,000 |
| i64 | float | 3,714 | 100,000 |
| i32 | double | 578 | 100,000 |
| i64 | double | 1,857 | 100,000 |

For each exponent e from zero through w - 1, let the spacing be
2^max(0, e - p), with p equal to 23 or 52 fraction bits. Start at 2^e,
move by -8 through +8 spacings, add half a spacing rounded down, then add
each integer from -2 through 2. Include zero, one, 16777215, 16777216,
16777217, 16777219, 2147483647 and the largest permitted input.
Discard out-of-range values and duplicates. Additional samples used
Python Random seeded with 20261230 separately for each pair and
`randrange(1 << (w - 1))`.

The integer oracle returned zero for zero. For positive x, choose e as
the highest set bit index, then divide x shifted left p bits by 2^e.
Round the quotient up if the remainder exceeds half the divisor or is
exactly half and the quotient is odd. Add the rounded quotient to
(e + bias - 1) shifted left p bits, using bias 127 or 1023. The sum
accounts for the implicit leading one and any carry into the exponent.

This checks the LLVM reference and the rounding rule. The separate
[parser and interpreter tests](../tests/float_cast_flags.rs) cover selected
i32 boundaries. The [Clang differential test](../tests/clang.rs) compares
native execution with the interpreter and compiled generated Rust.
