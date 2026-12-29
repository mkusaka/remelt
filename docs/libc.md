# Guest C library

The linker recognizes LP64 declarations of memcpy, memmove, memset,
memcmp, bcmp, strcmp, strncmp, strlen, strnlen, memchr and strchr. It
appends matching [LLVM definitions](../src/libc.ll) after user functions.
User definitions take priority. Unresolved and incompatible calls fail
validation. No native function or host address is required.

Each helper runs under normal guest initialization, allocation, depth and
fuel checks. Memory transfers use the existing intrinsics. Byte loops
stop at the first applicable bound, mismatch, terminator or match.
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
