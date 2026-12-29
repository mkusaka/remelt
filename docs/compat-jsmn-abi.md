# Calling the upstream JSMN parser from C

The [direct C regression](../scripts/compat-jsmn-abi.sh) compiles the
[upstream parser header](https://github.com/zserge/jsmn/blob/25647e692c7906b96ffd2b05ca54c097948e879c/jsmn.h)
directly as a translation unit with Clang. The emitter consumes that
LLVM IR unchanged. Its only C input is the digest-checked header.
The caller links the generated static archive and includes `remelt.h`.

## Replay

Use Linux x86-64 with Clang 19, mold, Python 3, GNU binutils, curl and
Rust 2024. Use Ohm locally. Run from the checkout.

```sh
REMELT=./remelt/remelt bash scripts/compat-jsmn-abi.sh
```

Set `REMELT` to a trusted extracted CLI or omit it to build from the
checkout offline. Set `JSMN_DIR` to a directory with `jsmn.h` and
`test/{test.h,testutil.h,tests.c}` for offline fixtures. All four files
must match the pinned SHA-256 digests. The script defaults to `-O0` and
`-Os`. To restrict it to `-Os`, pass `s` as an argument. Each Clang level
runs both the default Remelt emitter and `--opt`.

## What is compared

Only the native test runner records calls. It runs the 16 upstream tests
under four preprocessor configurations, recording each input buffer,
parser state, token array, return value and final parser and token bytes.
The native runner initializes unused token storage to zero so that every
byte can be compared. The consumer replays each record independently.
Its layout places the 12-byte parser first, the input immediately after
it, and tokens at the next four-byte boundary.

```c
struct remelt_result_jsmn_parse r = remelt_region_call_jsmn_parse(
    5000000, id, 0, 12, n, present ? offset : REMELT_REGION_NULL, count);
```

The [region API](c-abi.md) distinguishes offset zero from the null pointer.
The consumer requires a successful bridge status even when parsing invalid
JSON. It compares the signless 32-bit result, including negative parser error
codes, and the entire region, including input bytes and alignment padding.
Missing records and trailing bytes fail the test.

| Preprocessor configuration | Calls per build | Of which null tokens |
| --- | ---: | ---: |
| Default | 92 | 10 |
| `JSMN_STRICT` | 123 | 10 |
| `JSMN_PARENT_LINKS` | 92 | 10 |
| Both defines | 123 | 10 |

Each Clang and Remelt combination replays 430 calls. The default matrix
covers 1,720 comparisons across 16 archives, including 160 calls with null
token pointers. The same fixtures recur across builds. The consumer
reconstructs state for each call, so these comparisons cover incremental
input states without relying on persistent guest memory.
