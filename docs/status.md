# Release assessment

The signed 0.1.0 candidate passed the scoped M15 checks. No v1.0 tag, registry publication or
sandbox guarantee is implied. Gate numbers refer to [the roadmap](roadmap.md).
Run the linked checks on the candidate revision before releasing.
See the [e85560d review](candidate-e85560d.md) for scoped results.

| Gate | Available evidence | Scope and follow-up |
| --- | --- | --- |
| M0 | Ohm builds, mold, Clippy, nextest, SHA-pinned actions | [Hosted CI passed on e85560d](https://github.com/mkusaka/remelt/actions/runs/52490690213) |
| M1 | Assembly decoder, external bitcode adapter, [12 local tests on LLVM 19](llvm-versions.md) | LLVM 18–20 passed. [Signed CLI link comparison](linked-candidate.md) |
| M2 | SSA validation, freeze, PHI, select, shift poison tracking and [undef refinements](frontend.md) | Only the documented poison and undef forms have defined lowering |
| M3 | Initialization and range checks, allocation IDs, [Clang layout oracle](../tests/layout_properties.rs) | Complete target layouts, alias and provenance rules |
| M4 | [Standalone source and dependency-free crate](cli.md), native comparison | Expand semantic checks with each supported feature |
| M5 | [LLVM 19 opcode tests](coverage.md) cover one or more forms of all 65 opcodes | Extend operand, target and control-flow coverage with paired fixtures |
| M6 | Local callbacks, linking, slice I/O, private and internal globals, [heap](heap.md), intrinsics, [library calls](libc.md), [C ABI](c-abi.md) and [persistent state](instances.md) | External state, platform-specific varargs and host interfaces |
| M7 | [cJSON parsing and printing](cjson.md), [xxHash one-shot and streaming vectors](xxhash.md), [jsmn suite](jsmn.md), [scalar and buffer checks](final-regression.md), [zlib compression and expansion](zlib-roundtrip.md), [musl atoi](atoi.md) and [LZ4 round trips](lz4-roundtrip.md) and [stack VM](compat-stack-vm.md), [Lua arithmetic, bytecode and serialization](compat-vm.md), [libyaml scanning and parsing](libyaml.md), [libpng scanlines and image decoding](libpng.md), [QOI](qoi.md), [inih](inih.md), [JPEG transforms](libjpeg.md), [Git wildmatch](git-wildmatch.md) and [SQLite lexical operations](sqlite.md), [C++ expected callbacks](expected.md), [utfcpp validation and conversion](utfcpp.md) and [virtual dispatch](virtual-calls.md) | See [six optimization levels](optimization-levels.md). No whole-library guarantee |
| M8 | [Property, fuzz, mutation and coverage evidence](ci.md) | [Local line and branch measurement](candidate-coverage.md) has incomplete match-arm coverage |
| M9 | [Kani, Verus, Z3 and translation checks](formal-verification.md) | Conditional trace refinement. Universal compiler correspondence remains open |
| M10 | [Explicit trust boundary, Docker compiler and interpreter limits](../SECURITY.md) | Trusted programs only. Container verification includes C builds. Independent audit remains open |
| M11 | Unsigned range simplification, constant folding, [constant-offset field and slot promotion](promotion-proof.md) | The [Verus model](promotion-proof.md) assumes private storage and sufficient allocation budget. General aliases remain excluded |
| M12 | [Fixed-arity entry points](../tests/generated.rs) for scalar, acyclic and bounded-size loop fast paths | [Measured call overhead](entry-inlining.md). No native SIMD guarantee |
| M13 | [Translation and compiler costs](performance.md), [performance recheck](recheck.md) | [Verified source reuse](build-reuse.md) and [stack VM profile](stack-vm-performance.md) cover one build pattern |
| M14 | [Platform](portability.md) and [LLVM drift](drift.md) workflows | Windows x64, Linux ARM64 and macOS ARM64 passed on e85560d |
| M15 | [Linux two-build check](../scripts/release-check.sh) compares CLI binaries and tar archives and emits SHA-256 checksums | Passed [signed provenance](release.md), [external consumption](consumer-check.md) and all 15 jobs on one SHA under the [compatibility policy](compatibility.md) |

## Post-candidate checks

At [d00b52c](https://github.com/mkusaka/remelt/commit/d00b52ce7a1fb008c64a07954a4fec787f48dcfc)
the local [opcode run](../scripts/opcode_fixtures.py) compared 60 rows
against native Linux execution. It cross-compiled five Windows rows and
ran their Rust translations. The Windows native link check must still
run on the Windows host. The [typed C interface](c-bindings.md) and
[exception subset](exceptions.md) and [virtual calls](virtual-calls.md) require application-specific validation.
The [floating-point benchmark](float-performance.md) compares direct
lowering to an earlier compiler and Clang, including timing variability.
None of these results transfers the old candidate signature to this revision.

## Local validation snapshot

At [743b92f](https://github.com/mkusaka/remelt/commit/743b92f2082ef8494ae5cb9562ff2aadab169617)
the local Ohm run passed 98 nextest cases with one ignored timing benchmark.
Both formatting checks, all-target Clippy with warnings denied and release
compilation passed. The [packaging experiment](release.md) used identical
CLI sources. The [proof manifest](proofs.json) records hashes for the
implementation and verification sources in this tree. Consult the
[hosted run history](ci.md) for revision-specific results. GitHub Actions, cross-platform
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
the full main commit ID. It requires 16 hosted jobs across eight workflows,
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

## 0.2 validation

The [C package](c-abi.md) supports checked calls with explicit handles,
stateful execution and optional direct scalar calls. The read-only path
includes a [cross-crate structural test](../tests/zero_copy.rs).
[Musl search measurements](compat-search.md) separate the cost of copying
from dispatch and execution. [Counted loops](counted-loops.md) and
[vector operations](vectors.md) include reductions from optimized C.
The [translation checks](pair-proof.md) compare complete emitted functions
from unedited Clang output over every byte pair. See the [verification
contract](formal-verification.md) for the exact harnesses, including which
properties are bounded, conditional or limited to one input module.

### Production validation beyond the initial candidate

The direct region API replaces the hand-written IR adapters for
[LZ4](lz4-roundtrip.md). It also exercises [jsmn](compat-jsmn-abi.md)
from a C consumer with null token pointers. Other direct checks cover
[overlapping moves](c-abi.md), [vectorized copies](vectors.md), and
[read-only comparisons](region-performance.md). The read-only path
avoids duplicating the full input. General writes retain transactional
staging. [Inline storage](leaf.md) specializes small leaf frames while
keeping guest allocation and lifetime checks.

The local development run passed 185 nextest cases. One timing-only
benchmark was excluded. The [proof manifest](proofs.json) enumerates
the required checks. A separate dispatcher job must pass in addition
to those checks. Hosted validation requires all 16 jobs on the exact
revision. Results from older candidates are historical evidence only.
