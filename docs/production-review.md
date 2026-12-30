# Scope of the 0.2 production review

The current evidence supports evaluating individual, trusted workloads in
the documented subset. General-purpose LLVM translation and execution of
untrusted programs remain open. The 0.1 candidate assessment does not
carry forward to a new revision.

## Interpreting the recent tests

| Check | Observation under test | What still needs validation |
| --- | --- | --- |
| [Sign operations](../tests/float_sign.rs) and [generated checks](../scripts/prove-generated.sh) | Bit preservation, both precisions and fuel for the selected functions | Other floating intrinsics, constrained rounding and arithmetic NaN choices |
| [Scalar rounding and square root](../tests/floating.rs) | Clang builtins at two optimization levels, signed zero and tie cases, plus [instruction checks](../proofs/roundtrip.py) | Nondefault rounding modes, floating exceptions and NaN payload choices |
| [Fixed integer vectors](../tests/vector_funnel.rs) | Native and generated integer lane arithmetic across four element widths | Scalable vectors, vector calling conventions and target SIMD costs |
| [Floating vectors](../tests/lanes.c) | Floating arithmetic, shuffles, casts and FMA at two Clang optimization levels | Non-default FP environment, target-specific intrinsics and NaN payloads |
| [Record ABI](compat-records.md) | Unmodified musl and Emscripten clients, checked scalar pair returns and fuel on success and failure | Noncanonical record layouts and production workload latency |
| [Nonnegative conversions](nonnegative-casts.md) and [native comparison](../tests/clang.rs) | Selected signed C conversions and generated unsigned conversions on the promised domain | Other flags and poison when promises are violated |
| [C cleanup](../tests/computed_goto.rs) and [shared unwind destination](../tests/cleanup.rs) | Normal return, PHI selection, fuel, ordinary guest failure and unsupported edges | Foreign exception delivery, arbitrary catch types and nested Windows funclets |
| [Positioned calls](positioned-search.md) | Checked region and argument placement in the measured programs | Arbitrary native ABI layout, callbacks, shared state and whole-library performance |

## Remaining work by stage

- **Frontend.** The [instruction inventory](coverage.md) counts 65 opcodes
  with one or more supported forms. [Guest exception handling](exceptions.md) covers
  scalar and string pointer throws, cleanup and resumption with restricted Itanium
  and x64 MSVC handlers.
  Broader exception types and personalities still require separate validation.
  Track general poison, target layouts, vectors and pointer
  provenance separately from opcode counts.
- **Runtime and ABI.** [Private guest memory](atomics.md) does not model a
  shared guest scheduler. The [C interface](c-abi.md) uses explicit
  handles and regions, with a restricted scalar export surface. Test
  the caller's actual ABI, lifetimes and input sizes, including failures,
  before migration. Platform-specific variadic calls need their own ABI
  models.
- **Verification.** The [proof inventory](proofs.json) describes separate
  properties with distinct bounds. Full parser, optimizer and code
  generator correspondence remains open. Continue independent native
  comparisons because interpretation and emission share runtime code.
- **Isolation.** Check the [trust boundary](../SECURITY.md) for the
  intended mode. Fuel does not cover compilation, and a successful
  container regression does not supply an independent isolation audit.
- **Performance.** Measure native and generated code for the same revision,
  workload, batch size and hardware. Include translation time, peak memory
  and repeated calls. The current checks cannot establish native parity
  for arbitrary applications.

## Candidate decision

Use [release evidence](../scripts/release-evidence.py) for the exact
candidate SHA. Require all sixteen jobs across eight workflows and
verification of the signed, retained archive. A missing workflow leaves
the record incomplete. Record the consumer workload, toolchain, supported
inputs, observed costs and proof assumptions alongside that result.
Investigate every unexplained discrepancy before promoting the affected
path under the [compatibility policy](compatibility.md).
