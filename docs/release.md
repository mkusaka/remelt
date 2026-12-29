# Native CLI reproducibility check

Run `bash scripts/release-check.sh` from a Linux checkout. Install the chosen
Rust toolchain in advance and put its Cargo frontend on PATH. The script
supports the Ohm toolchain locally and standard Cargo in CI. It also requires
mold, a C linker driver that accepts `-fuse-ld=mold`, GNU binutils, Python 3
and coreutils.

The check snapshots the package manifests and source tree once. It then builds
the CLI twice from that snapshot in different directories with unrelated
source, target, Cargo home, user home and temporary paths. Each build runs
with a minimal environment, incremental compilation disabled, locked dependency
resolution and offline mode. The temporary Cargo homes are empty. The current
dependency-free CLI needs no registry cache.

Rust compiler flags remap local source, target and temporary prefixes. The
check inspects the ELF comment for mold, scans each binary for the actual
checkout, user home and temporary root as raw byte sequences and smoke-tests
`--help`. It compares the entire binaries byte for byte before printing a
single SHA-256 digest. The temporary tree is deleted on exit. This script
performs no packaging, signing, upload or publication.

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
