# Clang and LLVM version matrix

Dispatch [LLVM version matrix](../.github/workflows/llvm.yml) or inspect its
weekly run on Wednesday at 04:31 UTC. Main pushes touching the workflow, proof inventory
or release evidence checker also run this matrix. Each Ubuntu 24.04 x86-64
job installs the matching major versions from the Ubuntu archive, with
mold and official Rust 1.100.1. No external apt repository is added.

## Package availability and evidence

The Ubuntu Noble updates package index lists these amd64 package pairs.
Availability does not establish that the corresponding tests pass.

| Major | Clang package | LLVM package | Hosted execution |
| --- | --- | --- | --- |
| 18 | [clang-18](https://packages.ubuntu.com/noble-updates/clang-18) | [llvm-18](https://packages.ubuntu.com/noble-updates/llvm-18) | [18.1.3, 12 passed](https://github.com/mkusaka/remelt/actions/runs/52483208377/job/162362699038) |
| 19 | [clang-19](https://packages.ubuntu.com/noble-updates/clang-19) | [llvm-19](https://packages.ubuntu.com/noble-updates/llvm-19) | [19.1.1, 12 passed](https://github.com/mkusaka/remelt/actions/runs/52483208377/job/162362699740) |
| 20 | [clang-20](https://packages.ubuntu.com/noble-updates/clang-20) | [llvm-20](https://packages.ubuntu.com/noble-updates/llvm-20) | [20.1.2, 12 passed](https://github.com/mkusaka/remelt/actions/runs/52483208377/job/162362699455) |

The workflow selects Clang, llvm-as, llvm-dis and llvm-link from the same
versioned tool directory. It verifies executable identity and each major
version before testing. A missing package, different active tool or failing
test fails that matrix job. Other major versions still run. The job logs
record the resolved package versions because Ubuntu updates can change
patch releases. The lockfile and pinned Rust release do not freeze the OS.

## Reproduce the suite

Locally, activate Ohm and put one complete matching LLVM installation on PATH.
On Linux with mold installed, run the same test selection.

```sh
export RUSTFLAGS="-C link-arg=-fuse-ld=mold"
export CLANG="$(command -v clang)"
cargo test --locked --offline \
  --test clang --test heap_clang --test buffer \
  --test floating --test cli --test layout_properties \
  --test computed_goto --test libc_calls --test variadic \
  --test counted_loops --test vectors --test zero_copy
```

The tests exercise native integer, floating-point and heap comparisons,
transactional byte buffers, nested C record layouts, bitcode round trips,
module linking and offline compilation of a generated library.
The expanded suite also exercises local computed branches, libc
shims, variadic calls, fixed vectors, counted scalar loops and the
[cross-crate immutable load gate](../tests/zero_copy.rs). The
[vector tests](vectors.md) compile ordinary array loops at both
`-O2` and `-O3` with the default vectorizer. Native, interpreted and
generated results must agree on the emitted IR from each compiler. This suite
does not cover every LLVM instruction, guarantee cross-version bitcode
compatibility or test linking bitcode from different compiler releases.

The initial local x86-64 Linux run passed all 12 tests across these six
targets using Ohm 1.100.0-18, Debian Clang and LLVM 19.1.7 and mold 2.37.1.
The matching-tool checks also passed against that installation. Local
results for 18 and 20 remain unconfirmed. The hosted results above apply
to commit 4f90cd3 and use official Cargo on Ubuntu. Those 12-test
results predate the vector-loop and immutable-load checks. Consult the
workflow run for the target commit before relying on the expanded suite
for any particular compiler version.


The expanded local Linux x86-64 matrix passed 41 tests in 12 targets with
Ohm 1.100.0-18, Clang and LLVM 19.1.7, and mold. The suite included the
arithmetic, byte and word reductions at `-O2` and `-O3`. A subsequent
[structural field-promotion check](promotion-proof.md) passed separately.
The 18 and 20 jobs require their own evidence for this suite.
