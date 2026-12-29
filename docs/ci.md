# Build and verification

Use Ohm locally and Cargo on GitHub Actions. On Linux, install mold and set
`RUSTFLAGS="-C link-arg=-fuse-ld=mold"` for the compiler and tests.
The project has no default network dependency at runtime. The verification
tools and the separate fuzz workspace use third-party packages.

## Checks and evidence

| Check | Trigger | Evidence |
| --- | --- | --- |
| CI | Main, pull requests and manual runs | Stable Rust formatting, Clippy, nextest, doctests and release build |
| Extended verification | Main on runtime, harness, fuzz or extended workflow changes, Mondays at 03:17 UTC, and manual runs | Four independently reported jobs |
| Kani | Extended | Mask, signed interpretation, byte extension, wrapping arithmetic and four-byte pointer offsets in the actual runtime |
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
beta-2026-12-22 and edition 2024 verified all five harnesses in an isolated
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
