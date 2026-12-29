# Inline storage for leaf functions

The default dispatcher can keep small guest allocations in the local
`Machine`. This preserves explicit loads, stores, allocation IDs and
fuel charges. The optimization pass that promotes stack slots to scalar
values is independent and may eliminate the allocations before emission.

## Eligibility

The selector in [codegen.rs](../src/codegen.rs) considers the entire
module after the pure backends. The maximum entry allocation count must
be between one and eight. Each allocation must occur in the entry block
and reserve at most eight guest bytes. Branches may loop elsewhere but
cannot target the entry. Each function uses at most 128 registers.
Calls, variadic functions, globals, heap operations and bulk memory
instructions select the general backend. Any excluded operation in an
otherwise unused function also disables specialization.

The frame holds an array sized to the largest register file. The machine
uses the largest slot count and stores an explicit length and eight
optional bytes per slot. A slot of length zero still receives a unique
ID. Every allocation resets all eight initialization flags before use.
The only variable-size guest allocation is a separately staged host
buffer, when the caller supplies one. Transfer staging, argument order,
copy-back and the persistent instance wrapper use the shared routines.
Other components, including PHI staging and error strings, can still
allocate host memory.

## Why IDs remain contiguous

Only a newly constructed transfer machine can install a buffer. It gets
ID 1 before any instructions run. Local IDs advance monotonically within
an instance. There are no nested calls and no allocation in a loop, so
the live locals are exactly the final `depth` IDs. On return the active
slot count resets while the last issued ID is retained. As a result,
reusing the same array element cannot resurrect a pointer from a prior
call. [The lookup helper](../src/leaf_index.rs) checks the whole live
interval before subtraction. An empty interval rejects every local ID.

The allocator checks remaining memory before checking ID exhaustion.
The sum includes the buffer, so even one private byte can exceed the
limit when the buffer already occupies 16 MiB. The allocation-count
limit is unreachable with at most eight locals and one transfer buffer.
Read-only pointer encodings still give different diagnostics for loads
and stores. Bounds are checked before byte initialization.

## Evidence

[The regression tests](../tests/leaf.rs) force general storage by adding
one unused, ineligible function. They compare the resulting modules on
overlapping byte accesses, persistent instances, stale IDs, fuel,
pointer classes and staged buffer writes. They also check rejected
layouts and the 16 MiB boundary. The [pair proof](pair-proof.md) uses
the production machine, three actual guest allocations and the ordinary
four-block dispatcher.

The initial general-runtime proof spent time exploring tree maintenance
during a guest computation with no heap operations. Changing solver
slicing and object-bit settings did not resolve it locally. Inline
storage removes that code from eligible modules. An alternative
forward-only dispatcher required extra control-flow selection and was
unnecessary for this check. Only the storage specialization was retained.
