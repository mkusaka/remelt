# QOI image codec

[Run the comparison](../scripts/compat-qoi.sh) on x86-64 Linux with
Clang 19, mold, Cargo and rustc.

```sh
scripts/compat-qoi.sh --all
```

The script pins [the reference implementation](https://github.com/phoboslab/qoi/tree/ffb2d2cb74a1de60819b21b939f7209aa53e91c1)
by commit and archive SHA-256. Set `QOI_ARCHIVE` to a local copy of that
GitHub archive for offline use. Set `CLANG` to select the compiler and
`QOI_OPT` to choose 0, 1, 2, 3, s or z. The default is 2.
The client includes the unchanged header with `QOI_IMPLEMENTATION` and
`QOI_NO_STDIO` and compiles the entire translation unit to LLVM IR.

The native C build supplies 100 RGB and RGBA images across both color
spaces. Five sizes and five pixel patterns include solid colors, gradients,
repeated colors and lengths around the 62-pixel run limit. The comparison
checks complete encoded streams against native C and confirms the corpus
contains all six QOI chunk types. Each stream is decoded three times, using
its original channel count, forced RGB and forced RGBA. Dimensions, channel
count, color space and pixel bytes are checked against native C and the
original input with the requested channel conversion. The input region
and trailing bytes must stay untouched. Each guest allocation returned by
the library is released.

Use `--interpret` for both interpreter configurations, `--whole` for
generated Rust or `--opt` for optimized generated Rust. The complete run
checks 400 results per configuration. File I/O and invalid input recovery
are outside this comparison.

On the Clang 19 fixture, both interpreter modes matched the native
client at each of the six optimization levels. Both generated Rust
modes also matched for the default level, for 5,600 comparisons across
14 configurations.
