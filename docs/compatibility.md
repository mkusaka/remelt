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
- `run_with_buffer(name, bytes, args, fuel)` places the guest pointer first.
  Generated Rust also offers `run_with_buffer_at::<POS>(name, bytes, args, fuel)`.
  The zero-based position inserts the guest pointer among the scalar bit
  patterns in `args`. For example, a seed, pointer and length use
  `run_with_buffer_at::<1>("adler32_z", &mut data, &[1, len], fuel)`.
  The caller supplies the length explicitly. Position zero uses the same
  path as `run_with_buffer`. A position greater than `args.len()` fails,
  and failed calls never commit writes to the host slice. The Rust API
  accepts raw bit patterns, so the caller must select the correct position.
  The [generated C header](c-abi.md) derives it from the LLVM signature.
- `run_with_region(name, bytes, args, fuel)` takes arguments in declaration
  order. Use `RegionArg::Scalar(bits)` for a scalar and `RegionArg::Offset(n)`
  for each pointer into one shared byte slice. `RegionArg::Null` supplies a null
  pointer. Equal offsets alias. An offset
  equal to the slice length forms a one-past pointer. Reading or writing a
  byte there fails. Regions have one allocation boundary, so they do not
  enforce separate bounds on logical subranges. For overlapping inputs the
  caller must still respect any non-aliasing contract of the original C.
  The guest sees a private copy and only successful calls commit writes.
  Input and output each cost one fuel unit per byte of the entire slice.
  The Rust caller is responsible for matching argument kinds to the signature.
  For a guest pointer return, `run_with_region_pointer` checks the result
  before copy-back. It returns an offset, including one-past, or `u64::MAX`
  for null. A different allocation tag or excessive offset traps.
- `entry_N` and `NAME_N` are optional generated specializations. They are
  stable only within the generated artifact. The same restriction applies
  to read-only buffer entries `buffer_N` and `BUFFER_NAME_N`. Regenerate consumers together
  with their module. Function order, code layout, diagnostic wording,
  internal register IDs and exact fuel required can change across versions.
- Free functions have fresh state. [Instance](instances.md) preserves guest memory. No host pointer,
  shared guest memory or process isolation guarantee is implied.
- The optional [Linux C ABI package](c-abi.md) exports checked scalar
  and buffer calls. Its optional session API retains state across successful
  scalar calls. Its optional direct scalar calls abort on traps. The
  generated C headers define the contract. Native object compatibility
  with arbitrary original C declarations is outside this guarantee.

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

## Migrating from 0.1 to 0.2

Re-emit generated sources and headers together. Existing free functions
retain fresh state. Use an explicit instance only for stateful guest calls.
Check any previously unresolved declarations against the new [guest
library](libc.md) and review callback IDs after relinking. Recalibrate
fuel with the same optimization settings. Clients constructing development
IR manually must set the new function variadic flag.
