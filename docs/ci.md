# Build and verification

Use Ohm locally and Cargo on GitHub Actions. On Linux, install mold and set
`RUSTFLAGS="-C link-arg=-fuse-ld=mold"` for the compiler and tests.
The project has no default network dependency at runtime. The verification
tools and the separate fuzz workspace use third-party packages.

## Proof replay

The [verification contract](formal-verification.md) and [source inventory](proofs.json)
describe the current proof suite. Extended jobs check correspondence hashes
before invoking the solvers. Changes to the manifest also trigger the signed
candidate and the LLVM, portability, drift and isolation checks for the
same commit. Earlier measurements below refer to their original revisions.

## Checks and evidence

| Check | Trigger | Evidence |
| --- | --- | --- |
| CI | Main, pull requests and manual runs | Stable Rust formatting, Clippy, nextest, doctests, release build and deterministic runtime mutations |
| Extended verification | Main on selected runtime, code generation, harness, fuzz, compatibility script or extended workflow changes, Mondays at 03:17 UTC, and manual runs | Four verification jobs and the upstream suite |
| Upstream compatibility | Every extended run, changes to its own workflow on main, manual or reusable runs | Musl comparisons, [record returns and Emscripten search](compat-records.md), compiler-rt parity, LZ4 sizing and round trips, stack VM, jsmn, Lua VM shifts and zlib Adler-32 with Clang 19 and mold |
| Kani | Extended | Mask, signed interpretation, byte extension, wrapping arithmetic, shifts, unary operations, fuel accounting and four-byte pointer offsets in the actual runtime |
| Verus | Extended | Address packing, arithmetic, layout, memory, SSA, dominance, calls, store forwarding and trace simulation |
| Z3 and structural validation | Extended Verus job | Integer templates, floating predicates, conversion acceptance, private atomic operations and LLVM round trips |
| libFuzzer | Extended | Five minutes of UTF-8 parser and code generator inputs, seeded with loop, memory, layout, global, heap, poison, callback, aggregate, vector, stack checkpoint, record ABI and C++ exception cases |
| cargo-mutants | Extended | Test sensitivity to changes in the shared runtime, including arithmetic and memory |

The LLVM matrix, portability matrix, LLVM instruction drift and upstream
compatibility workflows each accept `workflow_call` and manual dispatch.
Each runs on pushes to main that change its workflow file. Drift also
runs when its checker changes. Extended verification calls upstream
compatibility once, including on changes to its workflow file or
`scripts/compat*.sh`.
For pushes, the seven additional release workflows each keep one running
and one pending run per ref. A newer push can replace the pending run
without interrupting an active proof or build. Manual and scheduled
runs use their run ID. Regular CI still cancels superseded work on the
same ref. A queued or superseded check contributes no release evidence.
Use the same candidate SHA for all required results.

### Verified hosted runs

- [Kani at 3f3ea19](https://github.com/mkusaka/remelt/actions/runs/52507705459/job/162445303417)
  passed 29 distinct harnesses across 30 executions, including the
  two-byte adapter and the four-byte extracted commit. The later
  all-width bit-count harness is outside that run.
- [Verus at 3f3ea19](https://github.com/mkusaka/remelt/actions/runs/52507705459/job/162445302943)
  verified 139 obligations in 13 units. The same job passed the 13,376
  scalar templates and floating and atomic checks for that revision.
  Later additions require a new successful run. The examples below
  describe earlier checks, before the suite expanded.

- [CI at 7c0cb7c](https://github.com/mkusaka/remelt/actions/runs/52479802686)
  passed formatting, Clippy, 98 nextest cases (one skipped), doctests,
  release build, deterministic mutations and isolated release comparisons.
- [Extended verification at 8f5f6bf](https://github.com/mkusaka/remelt/actions/runs/52478851087)
  passed eight runtime and three generated Kani harnesses, three Verus
  obligations and 8,731,236 libFuzzer runs in 301 seconds. Of 515 runtime
  mutants, 307 were caught and 208 did not build. None survived or timed
  out. Compatibility was skipped by the push policy on that revision.

The normal test suite enumerates all 65,536 byte pairs for arithmetic,
comparisons and shifts. It also checks integer widths 1 through 64 at their
sign and size boundaries, frame restoration and fuel exhaustion. The
reference for byte arithmetic uses Rust's fixed-width operations.

At 8f5f6bf, Kani used the preconditions and unwind bounds in `src/proofs.rs`.
A passing run covers those harnesses only. The Verus script extracts
the expression of `pack` from `src/runtime.rs` and fails if the function
no longer matches the expected shape. Its bit-vector assertions prove a
field relationship. They do not check allocation ownership, lifetime,
or whole-program translation. The Kani job checks a separate property
of the caller `gep`. A standalone run with Kani 0.69.0, Rust
beta-2026-12-22 and edition 2024 verified all eight runtime harnesses in an
isolated crate containing copies of the runtime and harness source. This covers the
functions as tested, independently of the GitHub Actions job.

To replay the Verus check with the toolchain in the workflow, run
`python3 proofs/pack.py > pack.rs`, then `verus pack.rs` and remove the
generated file. The local check with Verus 0.2026.12.27.fb52791 and Rust
1.100.1 reported three verified obligations and zero errors on that early
snapshot. The current pack unit includes range checks and yields seven
verified obligations across three proof functions.

For fuzz failures, minimize the input before adding a deterministic regression.
For surviving mutants, distinguish an observable missing test from an
equivalent change and record the rationale. A scheduled check is not evidence
of a passing run. Consult the run for the exact revision under review.

## Workflow maintenance

Keep permissions at read-only repository access and disable checkout
credential persistence. Run `pinact run -u` after editing workflow dependencies,
review the updated action SHAs and run `pinact run --fix=false --no-api`.
The offline check validates SHA syntax only. The initial pins used pinact
5.0.2. Verus is separately pinned by release and archive SHA-256.

## Local coverage-guided smoke run

The current UTF-8 target emits Rust before and after stack promotion,
unsigned narrowing and folding. It compares interpreter results and errors
at the first defined entry using input-derived arguments and 128 units of
fuel per invocation. For nonempty parameter lists it also compares a
32-byte guest buffer after each call. The fuzzer does not compile the Rust
it emits. A development build of this differential target ran 100,000 inputs in
526 seconds with Ohm, mold, libfuzzer-sys 0.4.13, 18 starting files,
seed 183, a 16,384-byte limit and a 90-second per-input timeout. No
mismatch, crash or timeout was reported. Instrumentation used inline
8-bit counters, comparison tracing and a PC table without AddressSanitizer.
The final corpus contained 1,036 entries. This result covers the target
with the iterator-based whitespace scan and an index-based digit scan,
before the move to enumerated digit scanning and loop register caching.

The older runs below predate these differential checks.

An isolated development snapshot of the parser and generator completed
100,000 input executions with seed 174 and 1,000,000 more with seed 175
and the accumulated corpus. No crash or timeout was reported. The second
run reached 973 coverage counters. This number depends on instrumentation
and is not a source-coverage percentage. The checks used Ohm 1.100.0-18,
mold and libfuzzer-sys 0.4.13 on x86-64 Linux. They exercise the parser
and source generator, without compiling or executing generated code.

With Ohm selected as in the README, run the following in a temporary
checkout. Keep generated corpus entries outside the checked-in seeds.

```sh
export RUSTFLAGS="-C link-arg=-fuse-ld=mold --cfg fuzzing -Cpasses=sancov-module \
-Cllvm-args=-sanitizer-coverage-level=4 -Cllvm-args=-sanitizer-coverage-inline-8bit-counters \
-Cllvm-args=-sanitizer-coverage-pc-table -Cllvm-args=-sanitizer-coverage-trace-compares \
-Cdebug-assertions -Cpanic=abort"
export CARGO_TARGET_DIR="$PWD/fuzz/target"
cargo build --release --target x86_64-unknown-linux-gnu --manifest-path fuzz/Cargo.toml
mkdir -p fuzz/corpus/parse
cp fuzz/seeds/*.ll fuzz/corpus/parse/
driver="$CARGO_TARGET_DIR/x86_64-unknown-linux-gnu/release/parse"
"$driver" fuzz/corpus/parse -seed=174 -runs=100000 -max_len=16384 -timeout=10
"$driver" fuzz/corpus/parse -seed=175 -runs=1000000 -max_len=16384 -timeout=10
```

## Standalone checks for generated code

Run `bash scripts/prove-generated.sh` with Ohm selected and Kani 0.69.0
installed. To use existing binaries, set `REMELT` and `KANI` to their paths.
The script translates three LLVM modules into a temporary directory, appends
one harness to each emitted Rust source and verifies each crate separately.

- The DAG harness calls the emitted `dag0` with a mutable fuel counter.
  Its shorter path costs three instructions and the longer one costs four.
  The proof quantifies over both 64-bit inputs, the branch condition and all
  initial budgets. It checks the chosen PHI value, insufficient-fuel errors
  and remaining fuel, including failed whole-block charges.
- The dispatcher harness runs the emitted `execute` with a budget of 11
  and an unwind bound of 12. A fixed loop swaps two arbitrary 64-bit
  inputs using simultaneous PHI assignments. A symbolic selector observes
  either register after one back edge.

- The third harness calls the public generated function after promotion
  and folding. For any input and budget, it checks that the result adds
  140 to the low byte modulo 256 and the success threshold stays at eight
  instructions. The script also checks for scalar backend selection.

The local Kani 0.69.0 run passed all three harnesses. Each result applies
to its own fixture. General translation correctness remains open.

The expanded six-seed corpus also completed 100,000 local libFuzzer runs
with seed 312, a 16,384-byte input limit and ten-second timeout. No crashes
or timeouts were observed in this Ohm release build.

See the additional [shift proof](shift-proof.md) for the width bound and
deferred oversized shift case. It compares two actual Rust emissions
against an independent checked arithmetic expression.

## Focused source coverage

The 2026-12-29 measurement on [b2a893a](https://github.com/mkusaka/remelt/commit/b2a893afe4b018afa8c6295dfaadd5fd370cedf7)
exercised 2,717 of 2,795 instrumented lines (97.21%) across the eleven
files below. The run passed 86 tests and skipped one ignored benchmark.
This snapshot meets the aggregate 95% line coverage goal for those files.
The measurement includes inline tests and excludes separate test files,
proof harnesses and generated Rust. LLVM reported no branch data.
Region coverage was 91.86%.

| File | Lines covered | Total lines |
| --- | ---: | ---: |
| buffer.rs | 30 | 30 |
| codegen.rs | 243 | 258 |
| dag.rs | 90 | 92 |
| dominance.rs | 90 | 90 |
| driver/verify.rs | 48 | 57 |
| interpreter.rs | 99 | 106 |
| main.rs | 144 | 151 |
| opt.rs | 65 | 67 |
| parser.rs | 1457 | 1488 |
| poison.rs | 67 | 70 |
| runtime.rs | 384 | 386 |

Use Bash on Linux with Ohm 1.100.0-18 selected, mold, Clang and LLVM IR
tools installed. Point `LLVM_BIN` at the directory containing
`llvm-profdata` and `llvm-cov` from an LLVM version matching
`rustc -vV`. This run used LLVM 23.1.5 from the Rust 1.100.1 llvm-tools
component and Clang 19 for IR fixtures. The executable glob is specific
to this Ohm build layout. The profile remains local.

```bash
(
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export CARGO_TARGET_DIR="$work/build"
export LLVM_PROFILE_FILE="$work/%p-%m.profraw"
export RUSTFLAGS="-C link-arg=-fuse-ld=mold -C instrument-coverage"
cargo test --locked --lib --tests --no-fail-fast
objects=()
for binary in "$CARGO_TARGET_DIR"/debug/build/remelt/*/out/*; do
    if [[ -f "$binary" && -x "$binary" ]]; then
        objects+=(-object "$binary")
    fi
done
"$LLVM_BIN/llvm-profdata" merge -sparse "$work"/*.profraw -o "$work/all.profdata"
"$LLVM_BIN/llvm-cov" report "${objects[@]:1}" -instr-profile="$work/all.profdata" \
    src/{buffer,codegen,dag,dominance,driver/verify,interpreter,main,opt,parser,poison,runtime}.rs
)
```

### Expanded local seed corpus

On the Linux x86-64 development tree based on ceb6129, the Ohm build
with libfuzzer-sys 0.4.13, release opt-level 1, seed 176, 12 LLVM inputs,
a 16,384-byte length cap and a ten-second per-input timeout completed
1,000,000 executions in 276 seconds. The driver reported 5,331 covered
edges and 15,053 features. These numbers depend on the instrumented
binary. This run used coverage instrumentation without AddressSanitizer
and exercised parsing and generation, not the behavior of generated code.

## Runtime mutation review

The [initial run](https://github.com/mkusaka/remelt/actions/runs/52472504753)
reported 13 survivors. A local replay on the updated runtime with Ohm
detected 12 of those 13 edits. The updated tests exercise the exact byte
and allocation limits, nested frame restoration, fresh frame marks and all
byte pairs for signed and unsigned min/max.

The [next run](https://github.com/mkusaka/remelt/actions/runs/52472794977)
also identified two distinct less-than mutations in the copy path.
The overlapping-range check remains enabled. The test suite
compares every source, destination and length in an eight-byte buffer
against snapshot semantics, including adjacent ranges.

The extended workflow runs mutations only against the library test suite
with two parallel workers. The `--cargo-arg=--lib` flag applies to the
build and test steps. This keeps compiler and CLI integration tests
out of the per-mutant loop. Normal CI still runs those integration tests.
The workflow command excludes two exact cargo-mutants 27.1.0 names.

- `src/runtime.rs:390:35: replace < with <= in Machine::copy` compares
  allocation indices after the equal-index case has branched away.
  For distinct indices both conditions select the same slice split.
- `src/runtime.rs:793:38: replace | with ^ in pack` combines an address
  masked to its high half and a zero-extended 32-bit offset. With no
  overlapping bits, OR and XOR always give the same value.

The workflow resolves those two lines by unique complete source text.
The repository configuration in `.cargo/mutants.toml` adds ten exact
names from the [2de4542 run](https://github.com/mkusaka/remelt/actions/runs/52794519699/job/163436197409),
adjusted to the current locations. They replace optimizations with their
general implementations.

- At 364:48, replacing the **source** right shift with a left shift
  makes the comparison false. A successfully resolved destination ID
  is a nonzero 32-bit value. The shifted source has 32 zero low bits.
  Looking up the source again with the same ID returns the same slot
  and checks the same offset, overflow and bounds before any write.
  The destination shift at 364:35 remains tested.
- At 382:36, disabling the 16-byte dense snapshot uses `copy_within`.
  Both preserve the original source bytes for moves in either direction.
  Bounds, fuel and the memcpy overlap check precede this branch.
- At 514:13, 515:13, 516:13 and 519:13, deleting a tracked load arm
  sends the same 1, 2, 4 or 8 bytes through the zero-filled buffer.
  Both paths read in order and trap on the first uninitialized byte.
  For these full widths the final mask leaves the little-endian result intact.
- At 546:21 through 549:21, deleting a dense store arm copies the same
  low 1, 2, 4 or 8 little-endian bytes of the masked value. The destination
  range was already checked. The tracked store arms remain tested.

Run `python3 -B scripts/review_mutants.py` before local cargo-mutants
runs and `python3 -B scripts/test_review_mutants.py` to check the guard.
Normal CI calls the guard from `scripts/mutation.py` independently of
the extended job. It checks the complete TOML settings and fingerprints
runtime lines 1–572 and 741–766, including the fallback implementations,
allocation IDs and mask. No library test reads its own source to detect a
mutation. Review all affected equivalences and locations against
`cargo mutants --list --no-config --file src/runtime.rs` before updating
the guard or configuration. A passing extended job alone cannot certify
the review. Local checks do not establish a full mutation score.

## Local runtime mutation results

On 2026-12-29, cargo-mutants 27.1.0 ran against the runtime at
[305cf13](https://github.com/mkusaka/remelt/commit/305cf135c8345e2528434cf35673d7f92f450c33)
with Ohm, mold and the library tests. The run used two workers, a
90-second timeout and the two equivalent edits described above, excluded
at their original locations (140:35 and 206:38). Of 460 candidates,
289 were caught, two survived, 169 did not build and none timed out.
The score over viable candidates was 289/291 (99.31%).

Both survivors changed the allocation ID limit from `GLOBAL_BASE - 1`
to `GLOBAL_BASE + 1` or `GLOBAL_BASE / 1`. At
[b2a893a](https://github.com/mkusaka/remelt/commit/b2a893afe4b018afa8c6295dfaadd5fd370cedf7),
the boundary test in `src/runtime.rs` caught both edits in `Machine::new_id`.
A separate one-worker run on that revision caught all 32 selected changes
to ID generation, allocation, release, restore, lookup and heap operations.
The selection matched `Machine::(new_id|allocate|heap_|release|restore|locate)`
and omitted synthetic `with Trap::` return replacements. This narrower
check does not supply a full mutation score for the heap revision.

## Coverage after vector lowering

An isolated copy of [0b89316](https://github.com/mkusaka/remelt/commit/0b89316d90f18a0d1c20cacdf6f88e4fe716a9ee)
used the same local instrumentation with the additional files
`src/vector.rs` and `src/driver/process.rs`. Across the thirteen files
3,365 of 3,482 lines were exercised (96.64%), along with 220 of 225
functions (97.78%) and 4,426 of 4,872 regions (90.85%). The runtime
covered 415 of 417 lines. No branch count was reported. This is a new
denominator. It predates the aggregate and callback implementation.

[Regular CI](https://github.com/mkusaka/remelt/actions/runs/52485546888)
passed the 113 tests and 17 deterministic mutations on that revision.
The [upstream job](https://github.com/mkusaka/remelt/actions/runs/52485547145/job/162370494213)
also passed, including the whole scalar LZ4 round trip and Lua shifts.
Those jobs do not substitute for the other matrix checks.

## Same-revision release checks

Run `python3 scripts/release-evidence.py FULL_COMMIT_SHA` with the full
40-character SHA of a main commit. This read-only check uses unauthenticated
public GitHub Actions endpoints. It checks CI, extended verification including
upstream compatibility, the LLVM and portability matrices, instruction drift,
Linux isolation, the full unpromoted dispatcher proof and the signed candidate. Main pushes changing the checker
trigger all eight workflows. Rerun missing workflows manually on main only
while it still points to the exact commit under review.

Each gate requires its named jobs to succeed, including every matrix target.
Only a newer run of the same workflow on that SHA can supersede a cancellation.
Independent failed runs still count. For reruns the checker reads GitHub's
latest attempt. It requires successful signing, verification and retention
steps on the candidate job. It checks the name, retention status, size and
ZIP digest metadata. It does not download artifacts, verify their signatures independently or publish them.
Exit status 0 means all configured checks passed, 1 lists outstanding gates
and 2 reports malformed input or unavailable evidence. Public API rate limits
can interrupt repeated checks. Run the offline fixtures with
`python3 -B scripts/test_release_evidence.py`.

[Native portability](https://github.com/mkusaka/remelt/actions/runs/52483208383)
passed on Windows x64, Linux ARM64 and macOS ARM64 at 4f90cd3.
[Linux isolation](https://github.com/mkusaka/remelt/actions/runs/52485547069)
passed the Docker launcher acceptance and rejection checks at 0b89316.
These results apply to different revisions and cannot jointly satisfy a
single release check.

[Extended verification at 0b89316](https://github.com/mkusaka/remelt/actions/runs/52485547145)
completed 7,771,708 fuzz executions in 301 seconds. Kani passed nine
runtime and three emitted-program harnesses. The newer promotion and
shift checks are additional targets. The [local fuzz results](fuzz-extension.md)
use an expanded seed set.

The [runtime mutation job on 0b89316](https://github.com/mkusaka/remelt/actions/runs/52485547145/job/162370494099)
tested 540 changes. Tests caught all 330 buildable mutants, 210 did not
compile, and none timed out. This score applies only to the configured
runtime filter with the equivalent changes documented above.

## LLVM assembly frontend timing

Build two Linux release binaries with the same Ohm and mold versions.
For the input, use the digest-checked LZ4 v1.10.0 sources listed in
[the compatibility script](../scripts/compat-lz4.sh). In the LZ4 source
directory compile with Clang 19 using
`clang -O2 -S -emit-llvm lz4.c -o bench.ll`. From the repository run
`python3 -B scripts/bench-frontend.py BASELINE CANDIDATE INPUT.ll --pairs 40`.
It validates the assembly, warms up each binary, alternates invocation
order, compares every generated source digest and reports process CPU
and wall time separately. Peak RSS is the largest individual sample.

The local comparison isolated the parser changes against 4680040.
The new cursor reuses successful lookahead and avoids creating errors
for routine end-of-line probes. Ordinary C input skips two line scans
when neither exception ABI marker is present. The input had 994,813
bytes, 24,729 lines and 53 definitions. Both emitted the same 1,317,495
bytes with SHA-256
`00b819b42b44370aa877d42b9311c89bb9a1e2c1bbf5c67e1a1cd037efcf77bd`.

| Operation | Build | Median CPU ms | Median wall ms | Peak RSS KiB |
| --- | --- | ---: | ---: | ---: |
| check | Baseline | 109.743 | 136.379 | 14,080 |
| check | Updated | 100.846 | 136.661 | 14,080 |
| emit --opt | Baseline | 167.672 | 205.991 | 15,360 |
| emit --opt | Updated | 109.209 | 179.136 | 15,360 |

A separate 12-pair run had median CPU times of 140.395 and 105.559 ms
for check, 143.219 and 142.183 ms for emission. Its emission wall time
rose from 163.435 to 176.738 ms. These shared-host samples do not show
a consistent wall-time improvement. The check measures one complete
translation unit and excludes compiling or running the resulting Rust.

### Runtime equivalence replay

After validating the filters, `scripts/mutation.py` compiles each of the
ten changes alongside the unmodified runtime. Each must match all 41,788
observations from [the replay](../scripts/mutation_observations.rs).
The cases cover tracked load initialization masks, dense store widths,
out-of-bounds accesses, overlapping copies, slot compaction and fuel
exhaustion. They compare values or traps, fuel and affected buffer bytes.
This finite comparison supplements the arguments above. It does not
establish equivalence for arbitrary machine states.
