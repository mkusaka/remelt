# tl::expected callbacks and typed exceptions

[The differential test](../scripts/compat-expected.sh) uses the original
`tl/expected.hpp` from [v1.1.0](https://github.com/TartanLlama/expected/releases/tag/v1.1.0).
Run it on x86-64 Linux with clang++ 19, C++17 headers, libstdc++, mold,
Cargo and rustc. Set `CLANGXX` for a versioned compiler. To work offline,
set `EXPECTED_ARCHIVE` to the GitHub source tarball. The script verifies
the same SHA-256 for local and downloaded archives.

```sh
scripts/compat-expected.sh --all
```

The C++ client passes values and errors through `map`, `and_then`,
`map_error` and `or_else`. Two callbacks call the pinned header's
internal `tl::detail::throw_exception` with an `int` or `unsigned` payload.
The throw expression is in the upstream header. The client catches each
type separately. Clang compiles the client at `-O2` with exceptions enabled.
The script checks for invoke, landing pad and throw instructions in the
LLVM input before comparing executions.

For every integer from −128 through 127, the native reference provides
a result and an eight-byte trace. The trace records which callbacks ran,
the terminal state and three unchanged sentinel bytes. Each engine must
match every result and trace, including these outcome counts.

| Value | Unrecovered error | Caught int | Caught unsigned |
| ---: | ---: | ---: | ---: |
| 148 | 71 | 19 | 18 |

Use `--interpret` to check both the initial and optimized module, or
`--whole` and `--opt` for the corresponding generated Rust programs.
The test covers scalar exceptions in a header-only C++ library. It
excludes the class exception thrown by a failed `value()` call.
`tl::bad_expected_access<int>` derives from `std::exception` and needs
class RTTI, a vtable and a nontrivial destructor.
