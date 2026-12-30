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

## Hosted comparison at 8326ebb

[Linux compatibility job](https://github.com/mkusaka/remelt/actions/runs/52691935392/job/163070513109)
completed the matrix with all normalized checksums equal. Median
nanoseconds per search, rounded to two decimal places:

| Query | Native C | Full machine | Named view | Fixed view |
| --- | ---: | ---: | ---: | ---: |
| Single | 5.38 | 361.62 | 12.51 | 11.89 |
| Batch | 3.90 | 179.29 | 12.54 | 12.47 |
| Keyed | 5.46 | 361.74 | 12.55 | 12.12 |

Keyed samples ranged from 5.38 to 5.51 ns for native, 360.19 to
363.52 ns for the machine, 11.77 to 13.36 ns for the named view and
11.87 to 12.27 ns for the fixed view. The fixed view took about 1/30
of the full machine time and 2.22 times the native time. The two view
ranges overlap, so these data do not establish a consistent advantage
for a fixed name. This run compares different paths in one build.
It does not measure the change between compiler revisions or predict
performance for other workloads.
