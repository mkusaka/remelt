# Release assessment

The current build is for evaluation. No v1.0 tag, registry publication or
sandbox guarantee is implied. Gate numbers refer to [the roadmap](roadmap.md).
Run the linked checks on the candidate revision before releasing.

| Gate | Available evidence | Remaining work |
| --- | --- | --- |
| M0 | Ohm builds, mold, Clippy, nextest, SHA-pinned actions | Confirm the hosted run on the release revision |
| M1 | Assembly decoder, external bitcode adapter, [12 local tests on LLVM 19](llvm-versions.md) | Repeat the hosted LLVM 18–20 tests on the candidate |
| M2 | SSA validation, freeze, PHI, select and variable-shift poison tracking | General deferred poison and undef semantics |
| M3 | Initialization and range checks, allocation IDs, [Clang layout oracle](../tests/layout_properties.rs) | Complete target layouts, alias and provenance rules |
| M4 | [Standalone source and dependency-free crate](cli.md), native comparison | Expand semantic checks with each supported feature |
| M5 | [LLVM 19 opcode tests](coverage.md) cover 53 subsets and 12 rejections | Unsupported categories and additional operand forms |
| M6 | Local callbacks, linking, slice I/O, private and internal globals, [heap](heap.md), intrinsics and abs shims | External state, varargs and host interfaces |
| M7 | [jsmn suite](jsmn.md), [scalar and buffer checks](final-regression.md), [zlib Adler](library-gaps.md), [musl atoi](atoi.md) and [LZ4 round trips](lz4-roundtrip.md) and [stack VM](compat-stack-vm.md), [Lua VM shifts](compat-vm.md) | Full upstream library test suites |
| M8 | [Property, fuzz, mutation and coverage evidence](ci.md) | Branch and full mutation scores, longer fuzz campaigns |
| M9 | [Scoped Kani and Verus checks](proofs.json) | General rewrite and translation proofs |
| M10 | [Explicit trust boundary, Docker interpreter runner and budgets](../SECURITY.md) | Independent isolation review, full process budgets and sandbox mode |
| M11 | Unsigned range simplification, constant folding, [two-slot promotion](promotion-proof.md) | Proven alias, range and escape analyses |
| M12 | [Fixed-arity entry points](../tests/generated.rs) for scalar, acyclic and bounded-size loop fast paths | Native SIMD performance and representative benchmarks |
| M13 | [Translation and compiler costs](performance.md), [performance recheck](recheck.md) | Cross-module caching and larger corpus measurements |
| M14 | [Platform](portability.md) and [LLVM drift](drift.md) workflows | Recheck all three passing native targets on the candidate |
| M15 | [Linux two-build check](../scripts/release-check.sh) compares CLI binaries and tar archives and emits SHA-256 checksums | Recheck [signed provenance](release.md) on the same SHA, review open gates and [compatibility policy](compatibility.md) |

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
- Guest memory is private. [Atomic operations](atomics.md) have sequential
  semantics here. [Host threads](loom.md) exercise independent invocations.
  A shared guest scheduler would require a new model and verification.
- Upstream compatibility is measured per source and build configuration. Recheck
  the exact source revision with each compiler version. Distinguish unsupported
  input from miscompilation, and block release on unexplained mismatches.

## Subsequent implementation checks

The [vector and writable-global revision](https://github.com/mkusaka/remelt/commit/0b89316d90f18a0d1c20cacdf6f88e4fe716a9ee)
passed 113 local tests with one benchmark ignored, including cross-group
continuations, deferred shift poison, fixed-vector lane order, guest
global lifetimes and the read-only output comparison. Clippy and both
format checks passed. See [the full LZ4 experiment](lz4-roundtrip.md)
for the separate vectorized execution result.

## Candidate review process

Use the [single-revision checker](../scripts/release-evidence.py) with
the full main commit ID. It requires 15 hosted jobs across seven workflows,
including provenance verification and retention of the reproducible archive.
Never combine green jobs from different SHAs. The [CI guide](ci.md)
describes the offline tests and the limits of that evidence.

The release scope is the [documented subset](compatibility.md). Unsupported
ABI features, shared-memory concurrency and arbitrary native integration
remain outside that contract. Evaluate defined executions against independent
native references and reject unexplained differences. A candidate may pass
the automation without establishing a proof for arbitrary LLVM inputs or
completing an independent isolation audit. No public package upload or
version tag is part of this check.

New local checks include 860 [parser replays](jsmn.md), 1,826
[stack VM executions](compat-stack-vm.md), 4,096 independent
[threaded invocations](loom.md), [bounded optimization proofs](promotion-proof.md)
and [consumer assembly inspection](entry-inlining.md). All are scoped to
their linked experiments. Results for the entire suite belong to CI on the
candidate revision.
