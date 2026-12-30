# Atomic instructions in a private guest

Remelt runs one guest thread with private memory. No host thread or callback
can observe intermediate guest accesses in this model. The frontend lowers
a subset of LLVM atomic instructions to scalar operations. This is suitable
only when the program needs the sequential result of these instructions.
It provides no synchronization with other threads, devices or processes.

## Accepted inputs

Default-scope nonvolatile accesses support i8, i16, i32 and i64.
Loads, stores and exchanges also transfer unmodified f32 and f64 bits
and 64-bit default-space guest pointers. Pointer compare-exchange
compares the guest representations without constructing host references. An alignment must be a power of two at least as large as
the operand in bytes. Atomic loads and stores require explicit alignment.
Read-modify-write and compare-exchange may omit it. Actual alignment is an
input precondition as with other guest memory operations.

| Operation | Accepted ordering |
| --- | --- |
| Atomic load | unordered, monotonic, acquire, seq_cst |
| Atomic store | unordered, monotonic, release, seq_cst |
| Fence | acquire, release, acq_rel, seq_cst |
| Atomic RMW and successful compare-exchange | monotonic, acquire, release, acq_rel, seq_cst |
| Failed compare-exchange | monotonic, acquire with acquire/acq_rel/seq_cst success, or seq_cst with seq_cst success |

The decoder rejects explicit synchronization scopes
and vector operands. Floating arithmetic updates are unsupported. Every location used for RMW or
compare-exchange must be initialized and writable.

## Lowering and validation

A fence consumes fuel as a no-op. Atomic loads and stores use ordinary
checked guest accesses. `atomicrmw` returns the original value and stores
the updated value. It supports xchg, add, sub, and, nand, or, xor, max,
min, umax, umin, uinc_wrap and udec_wrap. Given limit L, increment
returns the cell to zero when its old value is at least L. Decrement
resets the cell to L when the old value is zero or greater than L.
Both instructions return the old value.

Strong and weak `cmpxchg` return a [record](aggregates.md)
containing the original value and a success bit. A failed comparison
writes the original bytes back to the private location. For the weak
form, the guest always chooses the permitted execution with no spurious
failure. It does not simulate interference or weak hardware behavior. Fuel is charged
per lowered instruction. Host buffer copy-back still requires success.

[Tests](../tests/atomics.rs) check all thirteen RMW operations and rejected
forms. For the wrapping operations a native driver compares the original
byte and updated cell for all 65,536 combinations of byte and limit per
operation. The [symbolic check](../proofs/atomic.rs) compares the decoder
outputs at all four integer widths before and after optimization.

On x86-64 Linux, Clang 19.1.7 compiled C atomic builtins at -Os,
including one instance of each of the five instruction families. A native
-O2 driver supplied 25 successful and 25 failed compare-exchanges.
The interpreter before and after optimization and compiled optimized Rust
matched every return value and final buffer. These tests exercise sequential
behavior only. No concurrent memory model or interleaving proof is claimed.
