# Release assessment

The current build is for evaluation. No v1.0 tag, registry publication or
sandbox guarantee is implied. Gate numbers refer to [the roadmap](roadmap.md).
Run the linked checks on the candidate revision before releasing.

| Gate | Available evidence | Remaining work |
| --- | --- | --- |
| M0 | Ohm builds, mold, Clippy, nextest, SHA-pinned actions | Confirm the hosted run on the release revision |
| M1 | Assembly decoder, external bitcode adapter, [12 local tests on LLVM 19](llvm-versions.md) | Verify LLVM 18 and 20 on hosted runners |
| M2 | SSA validation, freeze, PHI, select and variable-shift poison tracking | General deferred poison and undef semantics |
| M3 | Initialization and range checks, allocation IDs, [Clang layout oracle](../tests/layout_properties.rs) | Complete target layouts, alias and provenance rules |
| M4 | [Standalone source and dependency-free crate](cli.md), native comparison | Expand semantic checks with each supported feature |
| M5 | [LLVM 19 opcode tests](coverage.md) cover 48 subsets and 17 rejections | Unsupported categories and additional operand forms |
| M6 | Linking, slice I/O, private and internal globals, [heap](heap.md), intrinsics and abs shims | External mutable state, indirect calls and host interfaces |
| M7 | [Scalar and buffer checks](final-regression.md), [zlib Adler](library-gaps.md), [musl atoi](atoi.md) and [LZ4 round trips](lz4-roundtrip.md) and [Lua VM shifts](compat-vm.md) | Full upstream library test suites |
| M8 | [Property, fuzz, mutation and coverage evidence](ci.md) | Branch and full mutation scores, longer fuzz campaigns |
| M9 | [Scoped Kani and Verus checks](proofs.json) | General rewrite and translation proofs |
| M10 | [Explicit trust boundary and budgets](../SECURITY.md) | Independent isolation review, full process budgets and sandbox mode |
| M11 | Unsigned range simplification, constant folding, private stack slot promotion | Proven alias, range and escape analyses |
| M12 | [Fixed-arity entry points](../tests/generated.rs) for scalar, acyclic and bounded-size loop fast paths | Native SIMD performance and representative benchmarks |
| M13 | [Translation and compiler costs](performance.md), [performance recheck](recheck.md) | Cross-module caching and larger corpus measurements |
| M14 | [Platform](portability.md) and [LLVM drift](drift.md) workflows | Confirm hosted cross-platform results and upstream suites |
| M15 | [Linux two-build check](../scripts/release-check.sh) compares CLI binaries and tar archives and emits SHA-256 checksums | Verify signed candidate, review open gates and [compatibility policy](compatibility.md) |

## Local validation snapshot

At [743b92f](https://github.com/mkusaka/remelt/commit/743b92f2082ef8494ae5cb9562ff2aadab169617)
the local Ohm run passed 98 nextest cases with one ignored timing benchmark.
Both formatting checks, all-target Clippy with warnings denied and release
compilation passed. The [packaging experiment](release.md) used identical
CLI sources. The [proof manifest](proofs.json) and [mutation and coverage
notes](ci.md) identify their own snapshots. GitHub Actions, cross-platform
tests and a release decision require separate review.

## Known limitations

- A successful translation requires valid input satisfying the subset contract.
  Unsupported semantics are documented in the [frontend](frontend.md). Unsupported
  operations must fail explicitly. Never replace missing behavior with a successful
  placeholder or disable a regression to widen the advertised subset.
- The interpreter shares primitives with the generated runtime. Use an independent
  native oracle alongside differential checks. A small passing proof does not
  imply full validation of the parser, code generator or optimizer.
- The current implementation is single-threaded. There is no modeled concurrent
  guest execution or shared scheduler to test with Loom. Add such checks alongside
  an actual synchronization design, before claiming support for atomics.
- Upstream compatibility is measured per source and build configuration. Recheck
  the exact source revision with each compiler version. Distinguish unsupported
  input from miscompilation, and block release on unexplained mismatches.
