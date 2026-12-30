# Memory state and byte access proofs

[The Verus model](../proofs/memory.rs) checks state transitions and small
executable counterparts of operations in [the runtime](../src/runtime.rs)
and [the buffer adapter](../src/buffer.rs). Run it from the repository
root with a matching Verus toolchain.

```sh
verus proofs/memory.rs
```

Verus 0.2026.12.27.fb52791 on x86-64 Linux reported **32 verified, 0
errors** locally. This is the verifier's count, including separate loop
and termination checks. The proof uses no local axioms, admitted results or
unchecked external bodies.

## Correspondence and assumptions

The [proof inventory](proofs.json) records SHA-256 review anchors for
the runtime, buffer adapter, replay scripts and proof sources.
The model is maintained separately. Changes to the code require checking
the correspondence again. The interpreter uses these primitives and
the general emitter includes the runtime text in generated programs.

| Production operation | Verified property | Boundary |
| --- | --- | --- |
| `new_id`, `allocate`, global installation | Checked 32-bit increment stops before the global range. Fresh dynamic IDs extend either the ordered stack or heap without aliasing. Distinct IDs give disjoint packed addresses for any offsets. | Heap membership includes writable globals. Read-only slots start at 0x80000000 and writable slots at 0xc0000000. Initial indices must be valid. |
| `restore`, `release` | A stack suffix retires its IDs, preserves the prefix and leaves heap IDs intact. Moving the last dense slot into a hole and repairing its index preserves every surviving identity. | The dense vector starts with distinct IDs. The implementation must update the appropriate stack or heap index as modeled. |
| [Stack checkpoints and variable arrays](stack-checkpoints.md) | Restoring above a frame floor preserves its caller prefix. A fresh ID at a reused nonempty boundary differs from the retired ID. An admitted byte product fits the remaining budget and consumes its exact fuel cost. | The model assumes ordered IDs, a valid initial stack and correct budget totals. Separate Z3 and Kani checks cover token packing and the admission guards. |
| `heap_free`, `heap_resize` | By induction over arbitrary finite allocation and deletion traces, a retired ID at or below the watermark stays absent. A successful nonzero resize of an existing allocation removes its old ID, preserves the byte prefix and leaves growth uninitialized. | The trace stops at ID exhaustion and does not reset the watermark. The guarantee is within one machine, with valid base pointers for heap operations. |
| `check_allocation`, `charge`, `restore` | Successful allocation respects the 16 MiB live-byte and 65,536-object limits. Replacement charges only the new size against the other live bytes. Popping any suffix subtracts its exact byte sum. Checked fuel subtraction succeeds exactly when affordable. | Sizes and totals use mathematical naturals. Restore begins with correct live totals, including persistent heap and global bytes. The allocation-count precondition in `budget` is for insertion. A resize at an already full object count is outside that lemma. |
| `locate`, `store`, `load` | The executable range check rejects overflow and past-end windows. Byte writes initialize exactly their window. Loads reject a missing byte, preserve initialized bytes and pad the unused high lanes with zero. | Address lookup and write permissions precede these checks. Widths are 1–64 bits. The model takes the masked little-endian prefix as input. A separate bit-vector check verifies full-word lane reconstruction and mask idempotence. |
| `copy` | A valid source snapshot transfers each optional byte, including uninitialized bytes, preserving length and untouched positions. This covers overlapping moves, identical ranges and zero-length writes. The partial-overlap guard matches intersecting unequal ranges. | Assumes standard slice copy semantics and successful range lookup. Read-only source bytes are represented as initialized. Zero-length operations bypass lookup in the runtime. |
| `with_buffer` | The tracked commit checks all bytes before writing. A dense allocation contains only initialized bytes and commits by direct slice copy. Failure preserves the complete caller slice. Success requires prior completion, sufficient copy-out fuel, matching length and fully initialized data. | The caller slice is exclusively borrowed. Prior argument, allocation, execution and access outcomes are summarized by a boolean. Fuel is the remaining budget at copy-out. |

The byte-window and commit functions use indexed loops in place of
iterator chains. They verify bounds, checked arithmetic, termination and
postconditions in Verus. The sequence and set proofs abstract away the
standard containers, allocator, binary search and the correctness of the
Rust compiler. They do not prove that every runtime call path maintains
the preconditions, or that the LLVM parser and generator are correct.
In particular, the proof gives no cross-invocation pointer guarantee or
protection against a caller forging an integer equal to a live guest
address. Runtime regression tests, generated-code comparisons and
[the source-extracted packing check](../proofs/pack.py) remain separate
evidence.

## Fixed-width and partial-width loads and stores

[The byte window check](../proofs/windows.py) starts after a successful
mutable access. It inspects the load arms in order and extracts each
sequence of checked byte reads. It also checks the store arms, fallback
loops, the complete mask body and the prefix before the mutable load.
Two source controls require rejection of an early return for width 13
and a low-bit flip after the mask computation. Z3 compares a lane-by-lane model with a
whole-word specification for every integer width from 1 through 64
in each representation. The original eight bytes and the store value
are symbolic. Tracked cells have symbolic initialization flags. Dense
cells have all flags set. Dense loads choose a word by byte count and
then mask the result, including for nonstandard bit widths. Unused high lanes model untouched neighboring bytes.

A load succeeds exactly when all required bytes are present. Its value
is the little-endian word masked to the requested width. Stores replace
the covered bytes, zero any unused high bits of the last byte, set the
initialization flags and preserve the suffix. The check assumes standard
byte conversion, slice copy and iterator semantics. It excludes address
resolution, permissions, read-only globals and concurrent modification.

Five changes must give counterexamples. They swap or duplicate load
operands, reverse store order, omit a partial-width mask or leave the
last byte's initialization flag unchanged.

## Actual runtime harness

Run `bash scripts/prove-buffer.sh` with Kani installed, or set `KANI` to
its standalone driver. [The harness](../scripts/prove-buffer.sh) copies the
reviewed runtime and buffer files into a temporary directory and includes
them unchanged in a standalone Rust unit with unsafe code forbidden.
It calls `with_buffer` with a two-byte caller slice and no extra arguments.
The input bytes, replacement bytes, a trap selector and initial u64 fuel
are symbolic.

The callback reads the original little-endian word, writes a replacement
through `Machine::store` and reads it back. One branch attempts a second
16-bit write one byte past the start. The harness requires success exactly
when this branch is not selected and fuel is at least four. On success it
checks the returned original word and the complete replacement slice.
All error paths must preserve both original caller bytes. The budget
covers two bytes in and two out. The callback performs no separate guest
block charge. This isolates the actual host adapter and memory methods
from code generation and instruction fuel accounting.

[Hosted Kani at 3f3ea19](https://github.com/mkusaka/remelt/actions/runs/52507705459/job/162445303417)
completed this full harness with unwind 4 and unwinding assertions enabled.
The result was 0 of 2,484 failed and 74 unreachable. Verification took
22.77 seconds on that runner. This covers a two-byte caller buffer, no
extra arguments and the specific callback above. It does not quantify
over arbitrary callback programs or buffer lengths.

On a heavily shared local runner,
Kani 0.69.0 reached CBMC but the default proof attempt exceeded a
420-second wall-clock limit. An earlier attempt with unwind 12 exceeded
480 seconds. Both outcomes are inconclusive. Neither establishes that
the unwind bound suffices or that the assertions hold. The separate
commit-path result below only covers its extracted code.

A diagnostic run passed `--slice-formula --drop-unused-functions` to
CBMC. Kani's verbose log already showed formula slicing and an earlier
unused-function removal pass. A direct replay of the instrumented GOTO
file reached propositional reduction after SSA conversion. We interrupted
the overlapping trials under local memory pressure. Run this harness by
itself when measuring resource use.

## Extracted runtime methods

[The method extractor](../proofs/runtime.py) copies the actual bodies
of `Machine::new_id` and `Machine::charge` and the checked global-base
constant. Its reduced machine tracks fuel, ID issuance, live bytes, a heap
slot, its index key and the exception tag. It fails if either signature or the partition changes. A method
body referencing a newly required field would fail compilation until the
model is updated.

```sh
(
    set -eu
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    python3 proofs/runtime.py > "$work/runtime.rs"
    verus "$work/runtime.rs"
)
```

The projection checks the exact success threshold and returned ID,
nonwrapping fuel subtraction and preservation of the allocation
watermark during a charge. For a non-null, nonzero heap resize it starts
after size conversion and pointer resolution. Successful replacement
updates the projected index and clears the old exception tag, even for
an unchanged byte count. Failure preserves the tag, index, watermark,
fuel and live-byte total. The model assumes a valid initial index.
It replaces container operations with their effects on the selected key.
Byte preservation and initialization are separate memory-model properties.

## Extracted commit path

Run `bash scripts/prove-commit.sh`. [This script](../scripts/prove-commit.sh)
extracts the runtime charge method and both commit paths following a
successful output lookup. A symbolic option selects a dense four-byte
slice or a tracked four-cell slice. The extracted Rust uses the production
slice copy, iterator scan and zip loop. Kani tests four arbitrary original
bytes, independent output bytes, the full range of u64 return values
and the full range of u64 copy-out budgets. Its reduced machine contains
only the fuel field. No caller, allocator or guest execution is included.

The harness checks that the host remains unchanged on insufficient fuel
or any missing output byte, including a missing final byte. On success it
checks all committed bytes and the returned result. It also checks that a
successful charge spends four units even when validation later rejects
uninitialized output, while insufficient fuel leaves the budget unchanged.

Kani 0.69.0 with CBMC 6.11.0 and unwind 5 reported **0 failed out of
692, 9 unreachable**. Verification took 85.88 seconds locally. The
reported caller-location and foreign-function constructs were unreachable.
This fixed-length check complements the arbitrary-length indexed Verus
model.

## Heap resize admission

[The resize check](../proofs/heap_resize.py) compares the runtime guards
with disjoint error conditions over mathematical integers. It shares the
[allocation checks](../proofs/buffer_import.py) and inspects the heap
lookup, release, allocation and resize bodies. Z3 ranges over all u64
request sizes, pointer words and fuel budgets, with either a 32-bit or
64-bit host size limit.

A null pointer requests a new object even when the requested size is
zero. A non-null base and zero size instead release the object without
charging fuel or issuing an ID. Replacing a live object can succeed at
the object count limit. The old size is credited before the byte budget
check. On success the model checks byte and object totals, fuel cost and
the separation of the fresh pointer from the old one. Failure leaves
these totals and the budget unchanged. Nine negative controls exercise
the branch order, pointer and size limits, accounting and fuel checks.

The model assumes consistent storage and map entries, valid prior
resource totals and successful host container operations. It projects
the heap map onto the requested ID. The separate Verus memory model
covers moved slots, retired IDs and prefix preservation.

## One-pass input import

[The import check](../proofs/buffer_import.py) compares the source of
`with_buffer`, the general allocator and the leaf machine against the
modeled control flow. It extracts the argument, live-byte, object-count
and ID limits. Z3 checks seven obligations.

* For a fresh machine, excess arguments fail first. Insufficient fuel
  fails before the memory check. Otherwise the input charge consumes
  exactly the slice length, even on a subsequent memory error. Both
  backends admit at most 16 MiB and issue token `1 << 32` on success.
* For a general machine already within the stated bounds, the subtraction
  guard agrees with the widened live-byte sum. The object count is
  checked before issuing an ID. Empty inputs still need a free slot and
  ID. The source check requires a stack allocation without a heap charge.
* The general machine imports a private `Vec<u8>`. Its bytes correspond
  to `Some` in the leaf machine and the tracked representation. At an arbitrary index,
  appending one initialized byte preserves equality with a sequence of
  absent cells filled in order. The completed prefix contains the input
  byte at every index. For the empty input this property is vacuous.

* For a copy between disjoint allocations, Z3 compares the resulting
  cell at an arbitrary index with a snapshot of the source. Either
  allocation may be dense or tracked. The model assumes valid source and
  destination ranges. For 1, 2, 4 and 8 bytes, it checks the initialized
  source cells required by each dense write. Removing the eighth check
  permits a missing byte to become initialized in the model.
  Same-allocation moves use the existing slice model.

* For a complete tracked source of 9 through 256 bytes, valid bounds
  and equal lengths force a zero source offset and include every cell.
  Given the standard ordered `Option` collection contract, a successful
  conversion preserves the source at an arbitrary index. Relaxing the
  length or initialization guard, or changing the byte encoding, produces
  a counterexample.

* When a successful destination lookup and a source pointer carry the
  same allocation ID, the source range check can reuse the destination
  slot. The model checks ID equality, source bounds and accepted end
  offsets on both 32- and 64-bit hosts. It assumes a live destination
  with a unique ID, an admitted length and a valid destination range.

* For a dense 16-byte move, Z3 compares a snapshot followed by sixteen
  stores with an arbitrary cell of the expected final allocation. The
  model permits identical and overlapping ranges in both directions.
  It assumes that the range and overlap checks already succeeded.
  Reading the evolving destination in either order and omitting the
  final store each produce a counterexample.

Twenty negative controls change snapshot handling, admission boundaries, error precedence,
ID matching, source overflow detection, end-point inclusion,
byte selection or initialization. The check models lengths representable
as u64 and assumes a host slice length fits usize, successful host
allocation, and the standard iterator and container semantics. It does
not model a whole guest invocation.

Host imports and writable globals start dense because every byte has
an initial value. Each machine owns a copy of its writable globals.
[The global extractor](../proofs/global.py) checks the installation
code separately from the Verus model of read-only slices. The dense
representation persists across stores, fills, moves,
copies from read-only globals and copies from another dense allocation.
Any request for mutable optional cells converts the destination once by
mapping every existing byte to `Some`. A tracked source preserves a
dense destination when the copied range is fully initialized and has
length 1, 2, 4 or 8. A complete, initialized tracked source of 9 through
256 bytes also keeps a dense destination by converting the source once.
This preserves both allocation IDs and keeps the allocations independent.
A later heap resize restores optional cells before adding an uninitialized
tail. Other nonempty tracked transfers require destination conversion.
The conversion preserves the guest allocation ID, byte count and fuel.
It can temporarily hold both vectors, and a small tracked write may incur
a full allocation conversion. The guest memory limit counts guest bytes.
Stack and dynamic heap allocations start tracked.
The [runtime tests](../src/template_tests.rs) compare both representations
across scalar widths, overlapping moves, saved locations, forward copy
prefixes and uninitialized transfers.

## Address index subtraction

[The address-index check](../proofs/address_index.py) uses
[the distance fixture](../tests/new_ir/address.ll) and a second version
that changes address spaces before reading the result address. It checks
the emitted entry in both optimization modes. For every 64-bit guest
pointer and signed i32 displacement, Z3 compares the checked GEP and
both address reads with a widened sum. Given enough fuel, success
requires and suffices that the input and resulting offsets each lie
in the range 0 through 2,147,483,647. Subtracting the two addresses
then gives the sign-extended displacement modulo 2^64.

The check assumes the admitted integral 64-bit layout. Neither address
needs to be dereferenceable. Replacing either checked read with a bitcast
must yield a counterexample in every variant.

## Extracted range checks

[The range extractor](../proofs/locate.py) copies the production
`Allocation` and `Cells` types, the length method, the offset expression in `Machine::locate`, the dense
slot check, and every statement after the lookup through the final `Ok`. It checks
the declaration of `Machine::storage` and keeps only that field in the
proof unit. From the repository root, run

```sh
(
    set -eu
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    python3 proofs/locate.py > "$work/locate.rs"
    verus "$work/locate.rs"
)
```

Verus reported **3 verified, 0 errors**. The proof checks the byte length
of both representations against the corresponding vector length. Fresh
allocations often occupy
slot `id - 1`. The direct lookup checks both the slot bound and the stored
allocation ID. If either check fails it uses the stack or heap lookup.
The proof `direct_slot` assumes that any matching slot equals the fallback
index. Under this uniqueness condition it returns the same index as the
fallback, even when no ID matches and the fallback denotes a missing
entry. It does not assume that allocation IDs remain dense after release
or resize. A regression test covers moved allocations, reused slots and
retired IDs.

For `locate_resolved`, the only precondition on the resolved index is
that it is inside the storage vector. For any pointer
bits and any `usize` request length, the extracted code succeeds exactly
when the mathematical sum of the low 32 pointer bits and the length fits
the selected byte vector. Success preserves the index and yields a valid
half-open range of exactly the requested length. Overflow in `usize`
returns an error. A zero-length request succeeds at the end of the
allocation and fails beyond it.

The range proof starts after lookup. It assumes a valid storage index and
does not establish allocation identity, liveness, read-only rejection,
or correctness of the stack search and heap map. It ends before the
mutable subslice borrow and says nothing about byte initialization.

## Extracted read-only global slices

[The extractor](../proofs/global.py) reads `Machine::global_slice` from the
runtime, checks `GLOBAL_BASE`, and emits the method as a standalone
function. It keeps both range lookups and the original closure expression
inside `Option::and_then`. Verus needs a typed closure and a postcondition
to reason about the combinator. It checks this postcondition against the
extracted expression. The proof uses the standard Verus library contracts
for checked subtraction, slice lookup and option combinators.

```sh
(
    set -eu
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    python3 proofs/global.py > "$work/global.rs"
    verus "$work/global.rs"
)
```

Verus reported **2 verified, 0 errors** with arbitrary boxed byte slices,
pointer bits and `usize` request lengths. Let the slot be the upper 32 bits
minus `GLOBAL_BASE` in mathematical integers, and the offset be the lower
32 bits. The result succeeds exactly when the slot exists and the offset
plus length fits that slot. The returned slice has the requested length
and byte sequence. This includes empty requests at the end of the object.
The proof does not cover global installation, selection of this helper by
the caller, error strings or the physical address of the returned slice.

As a local negative control, changing only `tail.get(..n)` to
`tail.get(..0)` in a temporary runtime copy caused Verus to reject the
closure postcondition. This checks that the extractor keeps the actual
lookup expression and the closure contract is independently enforced.

## Buffer argument placement

The [position adapter](../src/buffer_position.rs) starts with a newly
allocated guest token followed by all scalars. A forward shift of the
scalar prefix puts the saved pointer into its requested position.
The [Verus extraction](../proofs/position.py) uses the production guard,
indexing expressions and assignments and expands the Rust range loop
into a while loop with the same bounds. For any slice and index it proves
that out-of-range requests leave the entire slice unchanged. Otherwise
the pointer occupies the requested position, prefix scalars move down one
index, and the suffix retains its order and values. This does not assume
that argument values differ. Kani checks the unmodified range loop on a
five-word array with arbitrary contents and index.

## Multiple pointers in a single staged allocation

The [buffer harness](../scripts/prove-buffer.sh) includes the exact
[region adapter](../src/region.rs). For every 32-bit allocation identifier
and 64-bit size, offset and return word it checks the following properties.

- Scalar arguments preserve all bits and null resolves to zero.
- A representable offset up to and including the supplied size preserves
  the allocation identifier. Larger offsets are rejected.
- A zero return maps to the null sentinel. Every accepted nonzero return
  reconstructs the original word from the checked offset and allocation
  base. Results outside the region are rejected before the runtime commits.

[The region check](../proofs/region.py) inspects the conversion and staging
code and the ordering of calls in the generated paths. Z3 compares pointer
conversion with subtraction from a nonzero, aligned allocation base.
Distinct admitted offsets cannot alias. A valid one-past offset round
trips, while the null result maps to a separate sentinel.

For lists with at most 65,536 arguments, a prefix invariant checks that
the inline slice or spill vector receives each resolved word in order.
The first invalid argument stops the loop without invoking the guest.
The induction treats resolved values as arbitrary and assumes the index
of the first invalid argument, or the length when all arguments resolve.
The earlier conversion checks determine whether an offset is valid.

The error-order check models the input charge, memory limit, argument
count, resolution, guest trap, pointer return validation and output
charge in order. It assumes a fresh machine and models guest execution
as a trap or a successful call with an affordable cost. It stops before
the output initialization scan. Eight mutated paths must yield
counterexamples. [Region tests](../tests/region.rs) exercise actual
memory effects and rollback. All pointers share a guest allocation, so
C object boundaries and subrange lifetimes remain caller obligations.

## Leaf frames with fixed local storage

The [leaf proof](../proofs/leaf.py) reads the exact
[index helper](../src/leaf_index.rs) used in generated Rust. Given at
most eight live local slots and a valid allocation watermark, it proves
that lookup succeeds exactly for the live interval and recovers the
unique array index. Four arithmetic lemmas cover extending the interval,
restoration followed by a new frame, separation of the optional input
buffer and admission against the live byte budget. The optional buffer
uses ID 1. Each new local allocation increments the watermark. Returning
resets live depth without resetting that watermark.

The model assumes entry allocas execute at most once and no intervening
heap or global operation can create a gap. Those are eligibility checks
in the emitter. The [full dispatcher check](pair-proof.md) separately
executes the emitted slot implementation on a concrete Clang module.

[The Kani lifetime harness](../scripts/prove-leaf.sh) builds a two-slot
module and includes the actual generated allocator. It writes two
symbolic bytes, checks a load at an arbitrary 64-bit word, restores the
frame and allocates another byte. It requires the new slot to reject a
read before initialization, both old IDs to be rejected and the new
value to survive a write and read. The fixture uses the smallest
nonempty guest width and an unwind bound of four.

## Explicit zero initialization

The runtime extractor also copies the assignment in the zero-malloc pass
into a reduced instruction enum. Verus checks that the rewrite preserves
the destination and size operand, leaves unrelated instructions alone,
and that multiplication by one succeeds for every u64 size. Text checks
track allocation flags in both engines and the initial byte value in the
runtime. These checks do not prove that traversal visits every instruction,
or that a program reading uninitialized bytes under the strict policy
would have had the same behavior.
