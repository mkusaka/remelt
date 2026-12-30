# Guest heap contract

Dynamic allocations belong to one execution of the generated library or the
interpreter. Each allocation has an opaque, monotonically assigned 32-bit ID
in the lower half of the ID space. The low 32 address bits are a byte offset.
The upper half of the ID space remains reserved for module globals. The third quarter contains read-only
records and the last quarter contains writable records. Guest
addresses cannot be passed to host allocation APIs.

## Lifetime and initialization

- A heap allocation survives a function return, including a return to a
  caller that supplied a host buffer. Returning from a free entry function drops
  the entire guest machine. An explicit [instance](instances.md) instead
  retains live allocations across successful calls until it closes or drops.
- Ordinary heap storage starts uninitialized. Zeroed storage starts fully
  initialized. Copies and moves transfer the initialization status of each
  byte. Reading an uninitialized byte traps.
- A zero-size allocation yields a distinct token that can be freed. It has
  no accessible bytes. Freeing null succeeds. Freeing a non-base address,
  a stack or global pointer, or a previously released ID traps.
- Resizing a null pointer allocates ordinary storage. Resizing a non-null
  heap allocation to zero frees it and returns null. Other successful
  resizes always return a fresh ID, even at the same size. The common
  prefix retains its data and initialization state. A newly grown tail
  starts uninitialized. An invalid size, exhausted ID space, fuel failure
  or budget rejection leaves the original allocation live.

These choices specify Remelt's limited execution model. They do not emulate
every C allocator, platform-specific zero-size convention or allocation
failure path. Resource violations produce traps instead of a recoverable
allocator error code. The model does not expose host addresses or an
interoperable native allocator ABI.

## Accounting

Stack, buffer, global and heap storage share a 16 MiB live guest payload
budget and a limit of 65,536 live allocations. A resize counts only the new
size against other live allocations. Heap allocation and resize consume one
fuel unit per requested byte in addition to the enclosing block cost. A free
requires no byte charge. Guest limits exclude allocator metadata, initialization
flags, temporary host reallocations and container capacity. Use host process
limits for workloads that require an RSS ceiling.

## Storage and validation

A dense vector stores writable allocations. A separate sorted stack index
records the order of frame-local allocations. Heap entries use an ordered map.
Releasing a slot can move the last slot into its place. The runtime repairs
the moved slot's index while preserving the guest ID. This lets ordinary and
heap regions share bounds checks and bulk copies without an intermediate
buffer. Restoring a frame drains only its stack index entries.

The tests exercise interleaved frame restoration, heap release, pointer
invalidation after resize, full-budget growth, cross-region copies, overlapping
moves and allocation ID exhaustion.

## Explicit zero initialization

The CLI flag `--zero-malloc` and library function `opt::zero_malloc`
select the same allocation policy. Each lowered malloc of n bytes
uses a calloc of one element of size n. The transformation leaves the
instruction count and the charged allocation size unchanged. It does
not initialize stack slots, change realloc growth, extend lifetimes
or suppress bounds checks. Running the transformation twice has the
same effect as running it once. Optimization alone never enables it.

This is a deliberate choice of initial bytes. A successful comparison
under this policy gives no evidence that the code works for arbitrary
initial contents. For example, zlib 1.3.1 can copy an unset match position
before it has a usable match in deflate_slow. With the ordinary allocator,
the interpreter reported an uninitialized read for a one-byte input
at compression level 6.
