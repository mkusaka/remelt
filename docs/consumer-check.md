# External package consumer

Use a trusted Linux candidate and the [independent consumer check](../scripts/consumer-check.sh).
To produce a candidate locally, choose a new directory name and run the
ordinary [release check](release.md) first.

```sh
bash scripts/release-check.sh candidate
bash scripts/consumer-check.sh candidate
```

The consumer step requires Linux, Python 3.12 or later, readelf, mold and
Rust 2024 support. Use Ohm locally. The script accepts the two files from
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

## Local evidence

The Linux x86-64 experiment used the existing release binary with Ohm
1.100.0-18 and mold 2.37.1. The archive was created with `scripts/package.py`
and a locally computed checksum. Its SHA-256 was
`9d578167ed94d642db3f7f8973ee7cedcd9e4fe02da00dc95b4cc927dfa72870`.
The consumer passed 65,536 scalar pairs and 40 buffer cases. This was a
local packaging and consumption test. It did not create an attestation,
publish an artifact or establish byte equality with a hosted CI candidate.

A negative control appended one byte to an isolated copy of the archive.
The unchanged checksum caused the consumer check to stop before extraction.
