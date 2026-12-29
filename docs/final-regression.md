# Regression checks after scalar floating-point support

These checks re-exercise integer operations, branch lowering, guest memory and
the generated API after changes to the shared runtime and code generator. The
host was Linux x86-64 with Clang 19.1.7, Ohm 1.100.0-18 and mold 2.37.1.
All upstream files came from local copies verified by the scripts' pinned
SHA-256 checks. No upstream source is stored in the repository.

## C routines

Run each script with Bash. Every row covers Clang -O0, -O1, -O2, -O3, -Os
and -Oz in both default and Remelt `--opt` modes. Counts include repeated
execution under all 12 configurations.

| Script | Subject | Oracle | Successful checks |
| --- | --- | --- | ---: |
| [compat-compiler-rt.sh](../scripts/compat-compiler-rt.sh) | compiler-rt `__paritysi2` | Bit count modulo two | 2,359,296 |
| [compat-extra.sh](../scripts/compat-extra.sh) | musl `memcmp` | Native return value and unchanged bytes | 837,132 |
| [compat.sh](../scripts/compat.sh) | musl `__year_to_secs` | Native year conversion with both pointer modes | 240,012 pairs |

For offline reproduction, set `BUILTINS_DIR`, `MUSL_MEMCMP_SOURCE` and
`MUSL_SOURCE` as described in the [compiler-rt](compat-compiler-rt.md),
[byte comparison](compat-extra.md) and [calendar](compat.md) experiments.
The calendar harness tests both a null pointer and an output pointer for each
year. The byte comparison harness passes two ranges inside one guest buffer.

## C++ scope

A separate local probe used the following C++20 translation unit.

```cpp
template<unsigned K>
constexpr unsigned mix(unsigned n) {
    return (n ^ (n >> 7)) * K + 5u;
}
extern "C" unsigned probe(unsigned n) {
    return n & 1u ? mix<17>(n) : mix<31>(n);
}
```

Clang compiled this source to a native object and to LLVM assembly with
`-std=c++20 -O2`. A native C driver printed the unsigned return value for
each input from 0 through 65,535. Remelt emitted Rust with `--opt`. A Rust
driver printed the result of `run("probe", &[n], 100)` for the same inputs.
The two output streams were byte-identical.

The input contract is the [supported LLVM subset](coverage.md). The output
is Rust source. Clang resolved the template and inlined the selected functions
in the tested example. The C linkage on the native wrapper supplies a stable
symbol for the test. Generated Rust uses Remelt's entry points. This example
does not establish support for C++ exceptions, virtual dispatch, global
constructors, RTTI, C++ standard library dependencies or a general C or C++
ABI. The [frontend limits](frontend.md) still apply to every input language.
These checks cover specific routines and input ranges. They do not establish
whole-library compatibility or verify all floating-point behavior.
