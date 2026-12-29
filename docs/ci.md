# Build and verification

Use Ohm locally and Cargo on GitHub Actions. On Linux, install mold and set
`RUSTFLAGS="-C link-arg=-fuse-ld=mold"` for the compiler and tests.
The project has no default network dependency at runtime. The verification
tools and the separate fuzz workspace use third-party packages.

## Checks and evidence

| Check | Trigger | Evidence |
| --- | --- | --- |
| CI | Main, pull requests and manual runs | Stable Rust formatting, Clippy, nextest, doctests, release build and deterministic runtime mutations |
| Extended verification | Main on runtime, harness, fuzz or extended workflow changes, Mondays at 03:17 UTC, and manual runs | Four independently reported jobs |
| Upstream compatibility | Scheduled and manual runs only | Two musl differential scripts and a compiler-rt parity check using Clang 19 and mold |
| Kani | Extended | Mask, signed interpretation, byte extension, wrapping arithmetic, shifts, unary operations, fuel accounting and four-byte pointer offsets in the actual runtime |
| Verus | Extended | The extracted address packing expression preserves both the allocation ID and the offset |
| libFuzzer | Extended | Five minutes of UTF-8 parser and code generator inputs, seeded with a loop and a memory round trip |
| cargo-mutants | Extended | Test sensitivity to changes in the shared runtime, including arithmetic and memory |

The normal test suite enumerates all 65,536 byte pairs for arithmetic,
comparisons and shifts. It also checks integer widths 1 through 64 at their
sign and size boundaries, frame restoration and fuel exhaustion. The
reference for byte arithmetic uses Rust's fixed-width operations.

Kani uses the preconditions and unwind bounds in `src/proofs.rs`.
A passing run covers those harnesses only. The Verus script extracts
the expression of `pack` from `src/runtime.rs` and fails if the function
no longer matches the expected shape. Its bit-vector assertions prove a
field relationship. They do not check allocation ownership, lifetime,
or whole-program translation. The Kani job checks a separate property
of the caller `gep`. A local Kani 0.69.0 standalone run with Rust
beta-2026-12-22 and edition 2024 verified all eight runtime harnesses across two runs in an isolated
crate containing copies of the runtime and harness source. This covers the
functions as tested, independently of the GitHub Actions job.

To replay the Verus check with the toolchain in the workflow, run
`python3 proofs/pack.py > pack.rs`, then `verus pack.rs` and remove the
generated file. The local check with Verus 0.2026.12.27.fb52791 and Rust
1.100.1 reported three verified obligations and zero errors.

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
The script translates two LLVM modules into a temporary directory, appends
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

Each result applies to its generated fixture. Neither harness proves
translation correctness for arbitrary control-flow graphs.
