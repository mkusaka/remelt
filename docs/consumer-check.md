# External package consumer

Use a trusted Linux candidate and the [independent consumer check](../scripts/consumer-check.sh).
To produce a candidate locally, choose a new directory name and run the
ordinary [release check](release.md) first.

```sh
bash scripts/release-check.sh candidate
bash scripts/consumer-check.sh candidate
```

The consumer step requires x86-64 Linux, Python 3.12 or later, GNU
binutils including readelf, nm and objcopy, Clang, mold and Rust 2024
support. Use Ohm locally. The script accepts the two files from
a candidate directory and works entirely in a temporary directory.
It checks the compressed archive against the accompanying checksum,
requires the four expected regular members, uses filtered extraction,
compares the packaged VERSION to the executable and verifies a mold
linker marker. A checksum bundled beside an archive does not authenticate
the producer. Verify the provenance of external downloads before execution.

The extracted CLI validates and interprets a small mixed module. It
generates a dependency-free crate, verifies exact source equality and
rejects an attempt to overwrite the crate. A separate Rust application
depends on that directory by path. With an empty Cargo home, it generates
a lockfile offline and builds in locked offline release mode. The test
checks the mold marker on this executable too.

- Both the fixed entry and name-based API must return the unsigned byte
  difference for every pair of byte values. Nonzero high bits in the input
  arguments exercise width masking. One unit below the branch cost must fail.
- A loop updates a buffer and returns a wrapping byte sum. Eight lengths
  from 0 through 1,024 and five keys exercise empty buffers, zero bytes,
  all byte values and repeated data. For each case, the caller first tries
  a budget one unit below the exact cost of 6 + 13n. That attempt must
  preserve the input. The successful retry must commit precisely the
  expected bytes and return the independently computed sum.

## C application

The same extracted executable emits a C package for the two functions
above plus a counter initialized to seven. Both optional exports are
enabled. A C11 program linked with mold checks all 65,536 unsigned byte
pairs through checked and direct scalar calls. It also checks the counter
across session calls, independent ordinary calls, invalid handle kinds,
trap closure and release. A 17-byte transfer spans two whole words and
one partial word. An out-of-bounds guest write must leave the input
unchanged before a successful retry. The test builds the C package with
the locally installed toolchain. Candidate provenance covers the CLI
archive, not the later C build.

## Earlier Rust-only evidence

The Linux x86-64 experiment used the existing release binary with Ohm
1.100.0-18 and mold 2.37.1. The archive was created with `scripts/package.py`
and a locally computed checksum. Its SHA-256 was
`9d578167ed94d642db3f7f8973ee7cedcd9e4fe02da00dc95b4cc927dfa72870`.
The consumer passed 65,536 scalar pairs and 40 buffer cases. This was a
local packaging and consumption test. It did not create an attestation,
publish an artifact or establish byte equality with a hosted CI candidate.

A negative control appended one byte to an isolated copy of the archive.
The unchanged checksum caused the consumer check to stop before extraction.

## Local 0.2.0 development snapshot

On Linux x86-64 with Ohm 1.100.0-18, Clang 19.1.7 and mold 2.37.1, two
offline builds produced identical executables and tarballs. The extracted
archive passed the Rust checks and the new C application, including all
65,536 byte pairs in both C call modes, persistent state, trap closure,
buffer rollback and a successful retry.

| Product | Local SHA-256 |
| --- | --- |
| CLI | `de14d5d6e5aa2748587f48237eff42913a077c3d8b037a7c8ac82b5d2c4ab63b` |
| Archive | `dc4427d7f480ff99d59fc23baa10556831c28d06071ce4a22360ad7774e8dabf` |

These hashes identify an unsigned development snapshot taken before the
security policy documentation update. The policy is part of the archive,
so later snapshots require new checksums. Only the signed candidate job
can supply provenance for the reviewed main revision.
