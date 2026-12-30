# Variable stack allocations and checkpoint validation

A saved checkpoint reserves the upper 16 bits for tag `0x9000`, the next 31
for the last allocation ID and the low 17 for depth. This includes an
empty stack and the maximum depth of 65,536. The tag separates the token
from guest allocations, direct global addresses and code labels. An empty
save no longer equals the first read-only global address.

Restore checks the frame floor and current stack length before reading an
entry. The ID at that boundary must match the token. Reusing the same depth
with a fresh ID cannot revive a retired nonempty boundary. The token names
a boundary, not a unique save operation. Repeated saves at the same boundary
can return the same value. It is not an unforgeable capability. The contract
assumes well-formed stack intrinsics and no arithmetic on saved tokens.

A variable-length array checks the size product, remaining byte and object
budgets and ID availability before charging fuel. Only a successful charge
can reach allocation. A zero-byte object still needs an ID and an object
slot. As elsewhere, successful guest admission assumes host allocation can
succeed.

## Evidence and limits

- [Z3](../proofs/stack.py) checks the extracted packing constants, field
  recovery and lack of carry into the tag for all valid IDs and depths.
  The arithmetic check covers all nonnegative byte counts, including
  products above the u64 range. The check pins the production admission
  sequence and models the guard semantics. Regressions that shrink the
  depth field, overlap the fields or admit exhausted budgets must fail.
- [Kani](../scripts/prove-instance.sh) checks the actual packing helper and
  a projection of the actual save, restore, allocation and guard code.
  For a two-entry prefix it quantifies over token, floor and increasing
  dynamic IDs. For stride eight it quantifies over count, remaining ID,
  fuel and valid budget states. Vector lengths are supplied directly and
  terminal allocation and restore calls record their arguments. These
  harnesses do not model container internals or allocator failures.
- [Verus](../proofs/memory.rs) checks caller prefix preservation, stale
  boundaries after reuse and successful byte accounting on the abstract
  memory model. Its stack order and heap membership invariants are explicit
  assumptions. Correspondence of the entire memory implementation and
  arbitrary LLVM programs remains open.
