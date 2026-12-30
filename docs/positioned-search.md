# Positional buffer benchmark

Run `bash scripts/compat-search.sh --bench` on the same Linux toolchain
as the [binary search comparison](compat-search.md). The `keyed` rows
measure a musl binary search wrapper with a byte key first, the 128-byte
sorted buffer second and the element count last. This uses the public
`run_with_buffer_at::<1>` entry. The `single` rows use the same queries
and data with the buffer first. The emitted benchmark module now has
one extra function, so compare results within one run.

Compare `machine/keyed` with `translated/keyed` for the effect of
skipping buffer staging. Both invoke the same translated function. The
former explicitly allocates the guest buffer and moves its token to
slot 1. The latter borrows the bytes and reorders just the guest argument
words. The native baseline uses the same C wrapper as the LLVM input.
The `fixed/keyed` row uses `buffer_at_6::<1>` with the same argument
order, bypassing string lookup and the mutable public adapter.

Before timing, each Rust executable checks view eligibility, all 256
individual results, and unchanged input. Each timed sample must produce
the normalized checksum 32,768,000. Nine samples alternate execution order.
The output is minimum, median and maximum nanoseconds per search.
No timing threshold is used.
