# Remelt 0.1.0 candidate review

This record evaluates [e85560d](https://github.com/mkusaka/remelt/commit/e85560dde1c260ba1a548596e49ae77ed5a47546)
on main. The compiler and tests have the fingerprint in [coverage](candidate-coverage.md).
Documentation commits after that revision do not identify the signed binary.
Use the full commit when verifying provenance.

## Local build and consumer

Ohm 1.100.0-18, mold 2.37.1 and Clang 19.1.7 on x86-64 Linux passed
format checks for both manifests, all-target Clippy with warnings denied,
129 nextest cases, seven release-checker and five opcode fixture tests.
The optional timing case was ignored. Two fresh offline builds had identical
binaries and deterministic archives. These local SHA-256 hashes describe
a separate toolchain from the official Cargo build on GitHub.

| Local file | SHA-256 |
| --- | --- |
| remelt | `40472844cb4abe1e06396d17147034a8d19a0832e92a71841b2f3712d7229137` |
| remelt.tar.gz | `58dc488251bbbff11cdc06ec2f24064abd82e40f6316a6838e9fefe9ced09d99` |

The [downstream Rust consumer](consumer-check.md) built offline using
the unpacked CLI and a generated path dependency. It passed 65,536 scalar
pairs and 40 transactional buffer cases. The release tests also checked
the mold marker, file list, archive checksum and behavior on stale output.

## Input scope and comparisons

- [LLVM 19.1.7 inventory](coverage.md) documents 53 tested forms and
  12 rejected categories across 65 opcodes. One positive fixture is not
  proof of support for every operand combination.
- [Clang optimization matrix](optimization-levels.md) covers complete
  LZ4 and jsmn modules at six levels. Both interpreter modes passed
  684 compression round trips and 1,104 parser calls in total.
- The updated whole-module compatibility script passed 57 compiled
  vectorized -Os round trips and 4,096 dictionary lanes. It separately
  checked 57 inputs in each interpreter mode at -O0 and -O1.
- A local supplemental C experiment used 12 unsigned functions with
  ten operations each, 64 boundary input pairs and 4,032 seeded pairs.
  The operations used nonzero divisors and shift counts masked to 31.
  Clang -O2 supplied the answers. Six Clang IR optimization levels and
  two Rust emission modes produced 589,824 matching calls. This one-off
  experiment is not counted as a permanent regression suite.

## Interpretation

The [proof manifest](proofs.json) separates checks of runtime code,
specific emitted functions and mathematical models. The slot proof assumes
private nonescaping storage. The native-thread checks use disjoint memories.
No shared guest scheduler, arbitrary target ABI, full LLVM proof or
independent isolation review is claimed. The [security boundary](../SECURITY.md)
requires trusted inputs. The [VM profile](stack-vm-performance.md),
[inlining measurements](entry-inlining.md) and [build reuse](build-reuse.md)
explain performance tradeoffs. No wall-clock speedup is a release condition.

## Signed candidate

[GitHub Actions](https://github.com/mkusaka/remelt/actions/runs/52490690313/job/162387800528)
built the Linux x86-64 candidate with Rust 1.100.1 and official Cargo.
The job checked the external consumer, signed the inner archive's provenance,
verified it against the workflow and exact commit, then uploaded
[artifact 18133435688](https://github.com/mkusaka/remelt/actions/runs/52490690313/artifacts/18133435688)
with 14-day retention. The two layers have distinct SHA-256 digests.

| Layer | SHA-256 |
| --- | --- |
| Actions ZIP | `7ae92a64ad53555dfc009e62518de90f8a73200d5c0e221c41c76f763089d766` |
| Signed remelt.tar.gz | `9dc41f290c860c373d41ec38f180297a7ec881c256673d91bc87eb50c5010bc1` |

The downloaded ZIP contained exactly the archive and SHA256SUMS. Independent
digest checks matched the ZIP metadata and inner manifest. After unpacking
the ZIP, verify the archive before using it.

```sh
sha256sum --check SHA256SUMS
gh attestation verify remelt.tar.gz --repo mkusaka/remelt \
  --signer-workflow mkusaka/remelt/.github/workflows/candidate.yml \
  --source-ref refs/heads/main \
  --source-digest e85560dde1c260ba1a548596e49ae77ed5a47546
```

We passed the same downloaded archive to the external consumer using Ohm
and mold. All 65,536 scalar pairs and 40 buffer cases matched. See
[the paired CLI comparison](candidate-coverage.md#packaged-cli-comparison)
for 80 comparisons between the two packaged toolchains, including 20
byte-identical source outputs. The local release profile passed the same
129 tests as the instrumented debug profile.

The [full unoptimized LZ4 consumer](lz4-compile.md) independently passed
57 comparisons in each emission mode. Both emitted libraries matched
before appending test drivers. The measured compiler peak was approximately
1.8 GiB. These times and peaks are observations on a shared host.

## Final performance check

The optional affine test passed separately in the release profile. It
checks the sum of one million calls per sample with the name and operand
passed through a black box. Seven samples per variant gave medians of
2.97 ns for scalar dispatch and 10.05 ns with an extra function requiring
general code generation. The [direct cost check](../scripts/direct-cost.sh)
also compared a fixed-arity wrapper against handwritten Rust. The instruction
streams matched on x86-64, with three instructions and no call. These
observations are specific to this kernel, toolchain and host.

## Hosted evidence

The [regular build](https://github.com/mkusaka/remelt/actions/runs/52490690213)
passed all 129 normal tests and detected all 17 deterministic mutations.
The [LLVM matrix](https://github.com/mkusaka/remelt/actions/runs/52490690204)
passed on versions 18, 19 and 20. The [opcode drift check](https://github.com/mkusaka/remelt/actions/runs/52490690336)
and [Linux isolation job](https://github.com/mkusaka/remelt/actions/runs/52490690285)
passed. The latter covers the interpreter container with one valid and two
rejected requests. It does not cover compiling untrusted programs.

[Extended verification](https://github.com/mkusaka/remelt/actions/runs/52490690256)
passed the upstream suite, nine runtime and five emitted Kani harnesses,
and seven bit-vector/range and three slot-model Verus obligations.

The [portability matrix](https://github.com/mkusaka/remelt/actions/runs/52490690283)
passed on Windows x64, Linux ARM64 and macOS ARM64. This tests the native
subset of the suite. It does not provide signed archives for those targets.
The [signed CLI link check](linked-candidate.md) used two C modules at
three optimization levels. All six generated crates matched the native
oracle on 144 pairs each. Hosted libFuzzer executed 10,434,792 cases in
301 seconds. No crash or timeout was reported.

The [runtime mutation job](https://github.com/mkusaka/remelt/actions/runs/52490690256/job/162387801397)
tested 540 changes after the two [equivalent exclusions](ci.md). All
330 buildable mutations were detected. The other 210 were unviable.
No mutation survived or timed out. The signed CLI also passed all 53
positive opcode fixtures against native execution in both emission modes.

## M15 decision

All 15 required jobs in seven workflows passed on this exact revision.
Accept the signed Linux x86-64 **0.1.0 candidate** for trusted workloads
within the documented input contract. No unexplained output difference
remained in the exercised corpus. Recheck the revision using the command
below while the GitHub artifact remains available.

```sh
python3 scripts/release-evidence.py e85560dde1c260ba1a548596e49ae77ed5a47546
```

This decision covers the scoped [roadmap](roadmap.md) and does not authorize
a v1 tag or registry publication. Before expanding the contract, add
independent oracles for the new ABI or instruction forms, re-evaluate
the resource model and repeat the candidate checks. In particular,
do not use this build as a sandbox for untrusted uploads.
