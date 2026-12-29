# Native portability checks

The [Portability workflow](../.github/workflows/portability.yml) runs manually,
through workflow calls and on Thursdays at 04:41 UTC. Main pushes that
change the workflow or release evidence checker also run this matrix.
Each matrix job uses the official Rust 1.100.1 toolchain and bundled Cargo,
selects its target explicitly and runs the tests natively.

| Hosted runner | Target | Linker |
| --- | --- | --- |
| ubuntu-24.04-arm | aarch64-unknown-linux-gnu | mold via the system compiler driver |
| macos-15 | aarch64-apple-darwin | Apple system linker |
| windows-2025 | x86_64-pc-windows-msvc | MSVC system linker |

The action revision and Rust release are fixed. Hosted runner images and the
Ubuntu mold package can change. The workflow prints compiler, Cargo and
Linux mold versions. Use the log and commit SHA when reproducing a failure.
The build uses the checked-in lockfile with Cargo networking disabled.
Checkout and tool installation still need network access.

With Ohm selected locally, run the same suite on the host with
`cargo test --locked --offline --lib --test contract --test corpus --test optimization`.
Set `RUSTFLAGS="-C link-arg=-fuse-ld=mold"` on Linux. These checks cover library
semantics, instruction fixtures, deterministic corpus perturbation and
optimization invariants. They do not call Clang or LLVM utilities. They do
not establish foreign ABI compatibility, bitcode support or generated binary
performance on these platforms.

The initial local Linux x86-64 run passed 29 tests. [All three native jobs](https://github.com/mkusaka/remelt/actions/runs/52483208383)
passed on commit 4f90cd3. This result covers the selected suite and target
combinations at that revision.

## Embedded sources and line endings

A Windows checkout exposed an LF-only search across the GEP attribute
and function signature. The scalar emitter now locates the signature
and checks the preceding attribute after trimming whitespace. The C
library splitter accepts either line ending at closing braces. Git
attributes keep embedded sources and hash inputs in LF form by default.
A separate local copy with Rust, IR and documentation converted to CRLF
passed 65 checks across the library, opcode contract, corpus, C library
and optimization suites on Linux. The Windows job provides the independent
platform check.
