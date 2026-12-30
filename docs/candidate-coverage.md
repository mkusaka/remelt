# Candidate source coverage

The 2026-12-29 local snapshot used x86-64 Linux, Ohm 1.100.0-18,
rustc 1.100.0-dev (0b3807717), Clang 19.1.7 and mold 2.37.1. The profile
tools came from the Rust 1.100.1 llvm-tools component and both reported
LLVM 23.1.5, matching the backend in the instrumented compiler.

The source fingerprint is
`5aee672736c04226fc38a85ee155b7646702abe1244c0bb0691fd0ecde8f9325`.
Check it from the repository root on Linux before comparing results.

```bash
find src tests -name '*.rs' -print0 | LC_ALL=C sort -z | xargs -0 sha256sum | sha256sum
```

The fingerprint identifies the Rust sources and tests only. The harness
also reads repository fixtures, including the opcode table, assembly
examples and fuzz seeds. The profile is local evidence for this snapshot.
It does not attest to any hosted CI run.

## Measured results

The library and binary unit harnesses and 20 integration targets completed
with 129 tests passed, no failures and 1 ignored local benchmark. The
profile includes the aggregate, private atomic, vector, slot and poison tests.

| Scope | Lines | Regions | Functions |
| --- | ---: | ---: | ---: |
| 16 implementation files | 3,798/3,946 (96.25%) | 5,006/5,578 (89.75%) | 236/242 (97.52%) |
| All 40 instrumented files | 7,610/7,811 (97.43%) | 9,617/10,222 (94.08%) | 415/424 (97.88%) |

The first row counts instrumented code in the implementation files below,
including any tests defined inside those files. The second adds the 20
integration test files and four dedicated unit-test modules. Kani-only
proof harnesses were outside this build. Neither denominator includes every
physical line. In particular, Rust emitted into a string and compiled by a
child process has no coverage attributed to its generated source here.
The default profile had no branch counters. See the separate run below.

## Breakdown by implementation file

| File under `src/` | Lines | Regions | Functions |
| --- | ---: | ---: | ---: |
| `aggregate.rs` | 166/175 (94.86%) | 226/275 (82.18%) | 8/9 (88.89%) |
| `atomic.rs` | 121/126 (96.03%) | 165/199 (82.91%) | 4/4 (100.00%) |
| `buffer.rs` | 30/30 (100.00%) | 31/36 (86.11%) | 1/1 (100.00%) |
| `codegen.rs` | 334/348 (95.98%) | 492/515 (95.53%) | 16/16 (100.00%) |
| `dag.rs` | 128/131 (97.71%) | 161/168 (95.83%) | 7/7 (100.00%) |
| `dominance.rs` | 90/90 (100.00%) | 131/132 (99.24%) | 7/7 (100.00%) |
| `driver/process.rs` | 55/59 (93.22%) | 67/75 (89.33%) | 8/8 (100.00%) |
| `driver/verify.rs` | 52/59 (88.14%) | 49/64 (76.56%) | 3/3 (100.00%) |
| `interpreter.rs` | 111/118 (94.07%) | 197/222 (88.74%) | 10/10 (100.00%) |
| `lib.rs` | 3/3 (100.00%) | 3/3 (100.00%) | 1/1 (100.00%) |
| `main.rs` | 162/170 (95.29%) | 211/236 (89.41%) | 12/13 (92.31%) |
| `opt.rs` | 89/91 (97.80%) | 144/149 (96.64%) | 7/7 (100.00%) |
| `parser.rs` | 1,757/1,823 (96.38%) | 2,139/2,431 (87.99%) | 96/100 (96.00%) |
| `poison.rs` | 115/128 (89.84%) | 174/190 (91.58%) | 7/7 (100.00%) |
| `runtime.rs` | 415/417 (99.52%) | 606/618 (98.06%) | 39/39 (100.00%) |
| `vector.rs` | 170/178 (95.51%) | 210/265 (79.25%) | 10/10 (100.00%) |

## Reproduction

Use a fresh checkout with Ohm selected locally. Select a matching
`llvm-cov` and `llvm-profdata` directory via `LLVM_BIN`. Install matching
Clang and LLVM tools and put mold on PATH. The executable glob below
depends on Ohm's debug output layout. The instrumented target directory
and raw profiles must be empty before the run.

```bash
(
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/profiles"
export CARGO_TARGET_DIR="$work/build"
export LLVM_PROFILE_FILE="$work/profiles/%p-%m.profraw"
export RUSTFLAGS="-C link-arg=-fuse-ld=mold -C instrument-coverage"
cargo test --offline --locked --lib --tests --no-fail-fast
objects=()
for binary in "$work"/build/debug/build/remelt/*/out/*; do
    if [[ -f "$binary" && -x "$binary" ]]; then
        objects+=(-object "$binary")
    fi
done
"$LLVM_BIN/llvm-profdata" merge -sparse "$work"/profiles/*.profraw -o "$work/all.profdata"
sources=(src/{aggregate,atomic,buffer,codegen,dag,dominance,driver/process,driver/verify,interpreter,lib,main,opt,parser,poison,runtime,vector}.rs)
"$LLVM_BIN/llvm-cov" report "${objects[@]:1}" -instr-profile="$work/all.profdata" "${sources[@]}"
)
```

## Experimental branch instrumentation

The default profile has no branch counters. A second run repeated all 129
passing tests and the same ignored benchmark on the identical Rust source
fingerprint, using fresh target and profile directories. Ohm accepted the
experimental compiler option directly. To reproduce, replace the RUSTFLAGS
line in the procedure above with the following line.

```bash
export RUSTFLAGS="-C link-arg=-fuse-ld=mold -C instrument-coverage -Zcoverage-options=branch"
```

| Scope or file under `src/` | Covered outcomes | Instrumented outcomes | Coverage |
| --- | ---: | ---: | ---: |
| 16 implementation files | 977 | 1,128 | 86.61% |
| All 40 instrumented files | 1,052 | 1,214 | 86.66% |
| `aggregate.rs` | 38 | 46 | 82.61% |
| `atomic.rs` | 18 | 20 | 90.00% |
| `buffer.rs` | 4 | 4 | 100.00% |
| `codegen.rs` | 68 | 84 | 80.95% |
| `dag.rs` | 30 | 38 | 78.95% |
| `dominance.rs` | 32 | 32 | 100.00% |
| `driver/process.rs` | 6 | 6 | 100.00% |
| `driver/verify.rs` | 3 | 8 | 37.50% |
| `interpreter.rs` | 17 | 18 | 94.44% |
| `lib.rs` | 0 | 0 | Unmeasured |
| `main.rs` | 47 | 54 | 87.04% |
| `opt.rs` | 41 | 58 | 70.69% |
| `parser.rs` | 470 | 536 | 87.69% |
| `poison.rs` | 33 | 42 | 78.57% |
| `runtime.rs` | 129 | 132 | 97.73% |
| `vector.rs` | 41 | 50 | 82.00% |

The denominator counts outcomes LLVM reported for instrumented conditions.
A separate toolchain probe with `if n > 1 && n < 4` and a three-arm integer
`match` reported two true/false pairs for the short-circuit condition and
no branch record for the match arms. The measurement therefore cannot show
coverage of every control-flow edge, match arm or combination of conditions.
It is not an MC/DC result.

## Release-profile regression check

An independent run used an empty target directory with coverage flags removed,
the same Rust source fingerprint, Ohm 1.100.0-18 and cargo-nextest 0.9.154.
The CLI's ELF comment identified mold 2.37.1. The checked-in release profile
enables overflow checks. This procedure uses one build job and allows two
concurrent tests.

```bash
(
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export CARGO_TARGET_DIR="$work/build"
export CARGO_BUILD_JOBS=1 CARGO_NET_OFFLINE=true
export RUSTFLAGS="-C link-arg=-fuse-ld=mold"
cargo nextest run --release --locked --all-targets --build-jobs 1 --test-threads 2
readelf -p .comment "$CARGO_TARGET_DIR/release/remelt" | grep mold
)
```

Nextest ran 129 tests across 22 binaries. All 129 passed and the local
benchmark remained skipped. The passing test names and multiplicities
matched the instrumented debug run. No tested behavior required a debug
build. This checks the exercised inputs under both profiles without claiming
equivalence for arbitrary inputs or changing the release overflow policy.

## Packaged CLI comparison

After matching both archive SHA-256 digests and the local binary digest
against [candidate e85560d](candidate-e85560d.md), we compared the signed
GitHub build with the local Ohm build on the example and all nine fuzz
seeds. Exit status, stdout and stderr matched in all 80 paired invocations
of `check`, `emit`, `emit --check-output` and `run` across default and
`--opt` modes. All 20 Rust outputs matched byte for byte (162,495 bytes
default and 142,886 optimized). We ran the last function in each file with
1 for i1, 0 for pointers and 10 for other integers. Both builds returned
18 values and rejected the vector seed's null pointer in both modes with
`invalid allocation`. This comparison did not compile the emitted code.

## Current implementation coverage check

For a fresh Ohm branch-instrumented test run as above, keep the
build directory and run the following before removing the profiles.

```bash
LLVM_BIN="$LLVM_BIN" CARGO_TARGET_DIR="$work/build" \
    bash scripts/coverage-report.sh "$work/profiles"
```

The report fails below 95% line or 90% instrumented branch coverage
using unrounded counts. It also fails if an implementation source has
no counters or if the aggregate branch denominator is empty. It reports
all Rust files in src and src/driver except standalone test modules,
the Kani harness and ten source templates compiled only as part of
generated programs (borrowed, leaf, leaf_index and seven ABI templates). Inline tests are
still attributed to their implementation file. Use a clean build and
profiles with the matching source revision. The report cannot certify
that tests completed or that branch instrumentation covers every
match arm.

## Array and callback coverage follow-up

A local Ohm measurement used the production sources at
[c15e6fc](https://github.com/mkusaka/remelt/commit/c15e6fcd2d74effc931e720df2ed35a2cffa8c07).
The initial suite hit 8,750/8,991 lines and 2,648/2,996 branch outcomes.
Two assertions still classified supported literal array members as
invalid. The contract and struct tests now require acceptance and exercise
actual invalid element types separately.

Keeping the same production sources, we reran those suites and the
calling, driver, layout, link, operation, optimization and shape limit
suites. All 71 tests passed. With the original profiles retained, the
combined result was 8,825/8,991 lines (98.15%) and 2,763/2,996 branch
outcomes (92.22%). These figures include the initial test executions.
They describe a development snapshot, not the current release candidate.

## Wide operations and packed memory snapshot

The follow-up Linux branch-instrumented run used the same tool versions.
The final Rust source and test fingerprint, using the command above, is
`da47061e3d6c9ac1c61646360e6c11d2beec114b410ce9ed96cb6e2404f41331`.
This was an intermediate local snapshot before the Lua, libyaml and dispatch
changes. The two replayed tests include the split exception payload client
and the updated fastcc convention check.

| Scope | Lines | Branches |
| --- | ---: | ---: |
| Host implementation selected by [coverage-report.sh](../scripts/coverage-report.sh) | 9,551 / 9,739 (98.07%) | 3,058 / 3,288 (93.00%) |

The initial run passed 376 tests and ignored one local timing test.
Two failed. The C++ scalar payload client's rustc process exited without
a diagnostic. Splitting the generated client into groups of at most four
types retained every comparison. The other test rejected a newly supported
fastcc pair definition. It now checks the hidden result argument and
rejects the variadic form. Both passed on instrumented replay. The report
combines counters from both runs, measuring the same implementation.
The scope excludes tests, proof harnesses and Rust templates compiled
only in generated programs.

```bash
export CARGO_TARGET_DIR="$PWD/target-coverage"
export LLVM_PROFILE_FILE="$PWD/profiles/%p-%m.profraw"
mkdir -p profiles
export RUSTFLAGS="-C link-arg=-fuse-ld=mold -C instrument-coverage -Zcoverage-options=branch"
cargo +ohm test --locked --no-fail-fast -- --test-threads=2
LLVM_BIN="$(rustc +ohm --print sysroot)/lib/rustlib/$(rustc +ohm -vV | sed -n 's/^host: //p')/bin" \
  bash scripts/coverage-report.sh profiles
```

If the toolchain does not bundle llvm-profdata and llvm-cov, set LLVM_BIN
to the matching external LLVM tools directory instead.

## Generated memory helpers

The host test build includes the actual sources of the forward-copy,
saved-location and loop-load helpers through
[template_tests.rs](../src/template_tests.rs). These tests exercise both
overlap directions, uninitialized and read-only storage, cached and
uncached loads, fuel and deferred errors. The separate generated-program
tests exercise how the compiler selects and invokes the helpers.

A focused Ohm 1.100.0-18 run on x86-64 Linux passed all 12 standalone
runtime tests. LLVM reported 97/97 lines, 38/38 branch outcomes and
116/124 regions for the three helper files. The numbers do not include
the rest of the compiler. To reproduce with a matching LLVM_BIN, run
the following from the project root.

```bash
out=$(mktemp -d)
rustc +ohm --test --edition=2024 -A dead_code -C instrument-coverage \
  -Zcoverage-options=branch -C link-arg=-fuse-ld=mold src/runtime.rs -o "$out/run"
LLVM_PROFILE_FILE="$out/run.profraw" "$out/run" --test-threads=1
"$LLVM_BIN/llvm-profdata" merge -sparse "$out/run.profraw" -o "$out/profile"
"$LLVM_BIN/llvm-cov" report "$out/run" -instr-profile="$out/profile" \
  src/copy_prefix.rs src/saved_location.rs src/loop_load.rs
```
