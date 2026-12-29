# Release assessment

The current build is for evaluation. No v1.0 tag, registry publication or
sandbox guarantee is implied. Gate numbers refer to [the roadmap](roadmap.md).
Run the linked checks on the candidate revision before releasing.

| Gate | Available evidence | Remaining work |
| --- | --- | --- |
| M0 | Ohm builds, mold, Clippy, nextest, SHA-pinned actions | Confirm the hosted run on the release revision |
| M1 | LLVM assembly decoder and external bitcode adapter | Native bitcode reader and a tested version matrix |
| M2 | SSA validation, block interpreter, scalar freeze and PHI poison tracking | General deferred poison and undef semantics |
| M3 | Byte initialization, allocation IDs, lifetime and range checks | Complete target layouts, alias and provenance rules |
| M4 | Standalone source and cargo package, native comparison | Expand semantic checks with each supported feature |
| M5 | [Executable opcode inventory](coverage.md) | Unsupported categories and additional operand forms |
| M6 | Linking, slice I/O, read-only arrays, [heap](heap.md), intrinsics and abs shims | Mutable globals, indirect calls and host interfaces |
| M7 | [Scalar and buffer checks](final-regression.md), [zlib Adler](library-gaps.md) and [musl atoi](atoi.md) | Full upstream library test suites |
| M8 | [Property, fuzz, mutation and coverage evidence](ci.md) | Branch and full mutation scores, longer fuzz campaigns |
| M9 | [Scoped Kani and Verus checks](proofs.json) | General rewrite and translation proofs |
| M10 | [Explicit trust boundary and budgets](../SECURITY.md) | Independent isolation review, full process budgets and sandbox mode |
| M11 | Constant folding, conservative private stack slot promotion | Proven alias, range and escape analyses |
| M12 | Direct arithmetic and DAG lowering with edge PHIs | Loop structuring, SIMD and representative performance gates |
| M13 | [Measured translation and compiler costs](performance.md) | Incremental build and larger corpus measurements |
| M14 | Native platform and LLVM drift workflows | Confirm hosted cross-platform results and upstream suites |
| M15 | [Two-build comparison](release.md) | Resolve open gates, define stable API, produce reviewed signed distribution |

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
