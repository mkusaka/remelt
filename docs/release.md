# Native CLI reproducibility check

Run `bash scripts/release-check.sh` from a Linux checkout. Install the chosen
Rust toolchain in advance and put its Cargo frontend on PATH. The script
supports the Ohm toolchain locally and standard Cargo in CI. It also requires
mold, a C linker driver that accepts `-fuse-ld=mold`, GNU binutils, Python 3,
GNU tar and coreutils.

The check snapshots the package manifests and source tree once. It then builds
the CLI twice from that snapshot in different directories with unrelated
source, target, Cargo home, user home and temporary paths. Each build runs
with a minimal environment, incremental compilation disabled, locked dependency
resolution and offline mode. The temporary Cargo homes are empty. The current
dependency-free CLI needs no registry cache.

Rust compiler flags remap source, target, temporary and Rust toolchain
prefixes. The latter includes both logical and physical installation
paths because a local rust-src component can embed source locations
from the developer home. The
check inspects the ELF comment for mold, scans each binary for the actual
checkout, user home, Rust toolchain and temporary root as raw byte sequences and smoke-tests
`--help`. It compares the entire binaries byte for byte before printing a
SHA-256 digest. It packages each copy independently using an explicit file
list, fixed timestamps, fixed permissions, numeric ownership and no gzip
filename field. Both archives must match byte for byte. A clean extraction
must return 5050 from the triangular example.

Run `bash scripts/release-check.sh candidate` to retain the archive and
SHA256SUMS in a fresh directory. Verify with
`(cd candidate && sha256sum --check SHA256SUMS)`. An existing destination
is rejected. Without an argument all products are temporary. The archive
contains the CLI, version string, MIT license and security policy. It requires
compatible host libraries. This is an unsigned candidate. Local checksums
only detect changes relative to a trusted digest. Signing and publication
are separate maintainer actions.

## Scope

The comparison covers one host target and one installed toolchain. Both
builds use the same compiler, linker, system libraries and machine. A successful
result does not establish reproducibility across distributions or versions.
The path check covers the listed literal paths only. It cannot identify all
sensitive strings, encoded paths, unrelated build prefixes or embedded metadata.
Offline dependency resolution is not a network sandbox. Review dependencies and
the release inputs before any public distribution.

If registry dependencies are introduced, supply a reviewed offline dependency
source and update this procedure before enabling the check for that release.

## Local experiment

An x86-64 Linux run with Ohm 1.100.0-18 and mold 2.37.1 produced
byte-identical binaries. Both passed the literal-path scan and help smoke
test. The development snapshot's SHA-256 was
`a065c94f27e9f8e2d26f8b24cd066633e1243b07d23df376cda387c056878642`.
This diagnostic sample changes when source or build inputs change. Always
rerun the check on the intended release commit.

## Packaged candidate check

After introducing fixed-arity calls, two clean builds of the
[8f5f6bf source](https://github.com/mkusaka/remelt/commit/8f5f6bf6b85bc3375a9a161e89c6d01f9e761cfa)
matched on the same local toolchain. The version probe returned
`remelt 0.1.0` and the extracted example passed.

| Product | Local SHA-256 |
| --- | --- |
| CLI | `db1d103de487579c2e4626eb1ca93732c35f2360c69fd1eecf60c541803bdabb` |
| Compressed archive | `4f6eb20d8ecf9c58ea7401820cb97f0ca58557dbc3fc3fe031696282c47f0a37` |

No binary was published. These digests record the experiment and are not
signatures or checksums for a distributed release.

## Signed Linux candidates

The [candidate workflow](../.github/workflows/candidate.yml) accepts
the main branch only. It runs on manual dispatch and selected main-branch
changes including the workflow, packaging scripts, proof inventory and
release evidence checker. It uses official Rust 1.100.1 and mold on Ubuntu 24.04.
After tests, two independent builds must match, including their tarballs.
The [external consumer](consumer-check.md) then checks the extracted
CLI in an isolated temporary directory before signing. The tarball
contains no precompiled guest code or C archive. C packages generated
downstream depend on the consumer’s installed toolchain.
GitHub Actions signs build provenance for the exact inner tarball using
OIDC. The workflow keeps the tarball and SHA256SUMS as a workflow artifact
for 14 days. It does not create a GitHub release or publish a crate.

Choose a reviewed revision that has passed the release gates. Run the
workflow on main and confirm its commit matches that revision. Download
the artifact, unpack the outer ZIP and verify the inner file before use.

```sh
sha256sum --check SHA256SUMS
gh attestation verify remelt.tar.gz --repo mkusaka/remelt \
  --signer-workflow mkusaka/remelt/.github/workflows/candidate.yml \
  --source-ref refs/heads/main --source-digest "$REVIEWED_COMMIT"
```

Use the independently reviewed full commit ID for REVIEWED_COMMIT.
The attestation binds the artifact to its build. It does not imply full
LLVM compatibility, proof of semantic equivalence or approval for deployment.
A configured workflow is not evidence of an executed signing run.

## First hosted attestation

The [candidate run](https://github.com/mkusaka/remelt/actions/runs/52484577516)
for [7e19dda](https://github.com/mkusaka/remelt/commit/7e19dda8e6a0d9a3fcbb17de6ef69f0aac42668b)
passed the build, attestation verification and artifact upload. The
GitHub artifact wrapper digest was
`da790cb3d6d8261de7550a665dde86749061741a10d0af63b076ebc612763b78`.
Do not compare that digest to the inner tarball. Use the archive checks
above for the signed subject. This candidate predates vector lowering
and writable globals. It is not a signature for later commits.

The [0.2.0 development snapshot](consumer-check.md#local-020-development-snapshot)
also passed the external Rust and C checks locally. Historical results
apply only to the named artifacts.

## Offline source package

On a clean Linux checkout with Python 3.11 or later, mold and the selected
Rust toolchain, run `bash scripts/check-crate.sh`. Use `--allow-dirty` only
to test local edits. The check runs Cargo's packaging and build verification
in a temporary target directory, then compares the archived Rust, LLVM and
Python sources with the checkout along with the license, security policy,
README and example. It builds the CLI from the extracted package and runs
the triangular input through both the interpreter and a compiled Rust client.
Each must return 5050. CI uses the clean checkout path.

The printed archive digest identifies this local package. It can vary with
Cargo and the recorded Git revision. The check does not reserve a registry
name, upload a crate or establish release provenance.
