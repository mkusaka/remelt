# Guest C library

The linker recognizes LP64 declarations of memcpy, memmove, memset,
memcmp, bcmp, strcmp, strncmp, strlen, strnlen, memchr, strchr, strrchr,
qsort and bsearch. It appends matching [byte helpers](../src/libc.ll)
and [ordering helpers](../src/libc-order.ll) after user functions.
User definitions take priority. Unresolved and incompatible calls fail
validation. No native function or host address is required.

Each helper runs under normal guest initialization, allocation, depth and
fuel checks. Memory transfers use the existing intrinsics. Byte loops
stop at the first applicable bound, mismatch, terminator or match.
For `strrchr`, the scan records the last matching byte and stops only
after checking the first NUL. The search key is truncated to eight bits.
A zero key returns the terminator itself, and a missing key returns null.
Even after a match, the caller must provide initialized bytes through
the terminator. The tests include repeated keys, negative and oversized
keys, empty strings, bytes after NUL and a missing terminator.
Comparison uses unsigned bytes. Only the sign of a nonzero comparison
is portable, and bcmp promises only equality versus inequality. Treat
this linking policy as part of the ABI when replacing a custom libc.

[Native differential tests](../tests/libc_calls.rs) disable Clang builtins
to preserve calls. They compare the same IR with the interpreter and both
Rust emission modes at two optimization levels over all 256 byte values.
The [Verus model](../proofs/byte_scan.rs) proves first-stop and comparison
properties for accessible prefixes of arbitrary length. The caller must
supply initialized storage through the last byte actually visited. The
model assumes the stated extent exists. It does not prove allocation
resolution, IR decoding or correspondence of the emitted control flow.

[Symbolic transition checks](../proofs/byte_steps.py) read the eight
actual LLVM byte loops, check assembly and the shape of entry, PHI,
address, load, return payload and increment instructions, and translate
the branches into bit-vector expressions. Z3 must find no disagreement
with the reference next-step or return decision and byte read order for
any current offset, bound, key or pair of bytes. A flipped comparison
must give a counterexample for every function. This links guest source
to the mathematical recurrence. It still trusts the small checker and
LLVM validation and assumes successful loads when a byte is required.

For the ninth loop, `strrchr`, the checker extracts both comparisons
and the pointer selection from the guest IR. It verifies that each step
keeps the previous pointer on a miss, records the current pointer on a
match, and stops exactly at a zero byte. The two negative controls swap
the selected pointers and invert the termination condition. This covers
one iteration under the same accessible-storage assumption.

## Guest comparison callbacks

The LP64 ordering functions take a guest function pointer with signature
`i32 (ptr, ptr)`. The comparator must return a consistent negative, zero
or positive value for less than, equal to or greater than. Use guest
functions defined in the input module. Do not pass a host function
address. Indirect calls use the guest dispatcher's signature checks,
stack bounds and fuel budget.

- `qsort` uses in-place heapsort. It compares array elements and swaps
  their full object representations byte by byte. Keep each record,
  including padding, initialized and the whole array writable. Equal
  elements may change order. Arrays shorter than two do no work.
- `bsearch` uses a half-open interval and compares the key with a record
  in an array sorted by the same order. It returns a guest pointer to
  a matching element or null. With repeated keys, any match is valid.
  An empty array requires no comparator call.

For nontrivial operations, use a nonzero element size and an array
fitting the guest's 16 MiB bound. The helpers guard the product before
computing offsets. Normal guest accessibility checks still apply on
each access. The caller supplies the full array extent. Comparator
call counts and order may differ from a system library.

[Tests](../tests/libc_calls.rs) compare 72 seeds at two Clang optimization
levels against native execution, covering both directions, duplicate
values, empty arrays, hits, misses and fuel exhaustion. Additional IR
tests check three-byte records, oversize extents, invalid callbacks and
incompatible declarations.

### Index verification

[The Z3 replay](../proofs/order.py) reads the arithmetic, comparisons
and selections for the loop updates from the guest IR. Every obligation
checks that its domain has a witness. Six single-expression mutations
must each produce a counterexample.

- Binary search strictly shrinks any nonempty interval after a miss.
  Given a consistent sorted order, any matching index in the interval
  remains inside it after the update. The midpoint always names an element.
- Heapsort decreases the sum of its build cursor and active length on
  each outer iteration. A sift chooses an in-range, strictly larger index
  whenever it descends. A byte exchange advances to the record size.

These are local arithmetic properties over mathematical integers. The
16 MiB admission bound keeps selected indices and their doubles within
the guest word. In the extraction phase the unused predecessor of zero
can wrap, but the select discards it. The checks take the control flow,
comparison contract and loop entry conditions as premises. They do not
prove the heap invariant, sorted output, callback behavior or equivalence
of the entire generated program.

### Heap order and preservation

The [array proof](../proofs/heapsort.py) checks the following induction
over integer ranks for any fixed, consistent total preorder. Equal ranks
allow arbitrary ties. The active heap is the prefix of length h. Every
later rank dominates every earlier rank when its index is at least h.
This suffix property is initially vacuous.

1. All internal nodes lie below floor(h/2). Building in descending
   order introduces one possibly bad parent s at a time.
2. In a sift the processed edges are ordered except at the cursor r.
   When the parent of r is in the processed range it dominates the
   children of r. Swapping with the largest child preserves both
   conditions and the suffix property. At a leaf or when the cursor
   dominates that child, all processed edges are ordered.
3. Induction on the child index shows the root dominates every heap
   rank, since its parent index is strictly smaller. Moving that root
   to the end extends the suffix by one. The shortened heap satisfies
   the sift precondition at zero. With one active rank the entire
   array is ordered.
4. Swapping any two different positions preserves their combined
   multiplicity for an arbitrary rank and leaves all other positions
   untouched. Induction over swaps gives the same rank multiset.

Each preservation check asks for a counterexample at arbitrary indices,
using only finitely many instances of the incoming invariant. The solver
checks an inhabited premise and rejects mutated child choice, extraction
and swapping. The model treats completed record exchanges as atomic.
The correspondence to the LLVM control flow and byte swaps is reviewed
separately. This is not an end-to-end proof of emitted code or of the
caller's comparator.

The byte-level induction in [order.py](../proofs/order.py) extracts the
GEPs, loads, stores and successor from the guest swap loop. For two
disjoint initialized record ranges, after i iterations their first i
bytes are exchanged and all other bytes are unchanged. The initial
condition is the original memory. One iteration establishes the property
at i + 1 at an arbitrary address, including outside both records. Together
with the byte-loop exit check this gives a full record exchange on success.
This check assumes valid guest addresses, sufficient resources and the
ordinary semantics of scalar byte operations.

## Guest allocator tables

A pointer initializer in a global may name a declared LP64 malloc,
calloc, realloc or free with matching arguments and return type.
The linker gives these functions guest tokens and uses the existing
checked heap operations inside the wrappers. No host address is imported.
Indirect calls pay normal guest call and instruction costs. The
[cJSON client](cjson.md) exercises the default allocator table.
