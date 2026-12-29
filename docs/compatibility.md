# Compatibility policy

## Supported surface

For release review, the compatibility surface consists of the documented
[CLI](cli.md), the [input subset](frontend.md), the [guest memory and fuel
model](backend.md) and the public functions in generated code. Rust 2024
and the standard library are required. A release must state its tested
LLVM and Rust versions. A version in a workflow file is not a passed test.
The translator crate's public IR structures, parser helpers, optimization
entry points and proof scaffolding are development interfaces. Constructing
IR directly bypasses validation.

- `run(name: &str, args: &[u64], fuel: u64) -> Result<u64, String>` accepts
  argument bit patterns. Integer arguments are truncated to their declared
  widths. Floating-point values use their IEEE bit representations.
- `run_with_buffer`, when available, takes the buffer after the name. Its
  first guest argument is the virtual buffer address. A failed call does
  not commit guest writes to the host slice.
- `entry_N` and `NAME_N` are optional generated specializations. They are
  stable only within the generated artifact. Regenerate consumers together
  with their module. Function order, code layout, diagnostic wording,
  internal register IDs and exact fuel required can change across versions.
- Each call has fresh state. No cross-call memory, host pointer, C ABI,
  threading or process isolation guarantee is implied.

## Changes and release evidence

During 0.x, changes to the supported surface require a minor-version
change and documented migration guidance. After 1.0, removing a supported
command, signature or input form requires a major-version change. New
accepted forms may be added in minor releases. Corrections to miscompilation
or rejection of invalid input may ship in patches with regression tests.
Use `--check-output` to detect generated source drift. Always compare
observable behavior independently when upgrading.

Before promoting a candidate, record its exact commit, compiler versions,
platform results, supported opcode inventory, proof assumptions, upstream
checks, timing measurements and signed archive verification. Any unexplained
wrong result on a supported input blocks promotion. Preserve a reproducer
and test the affected revision and proposed fix. Review the [security
boundary](../SECURITY.md) and [release gates](status.md) with the evidence.
The current development build carries no 1.0 compatibility claim.
