# JSON parser compatibility

Run `bash scripts/compat-jsmn.sh` with Clang, mold, Rust and the selected
Cargo frontend. To run offline, point `JSMN_DIR` at an existing checkout of
[jsmn](https://github.com/zserge/jsmn/tree/25647e692c7906b96ffd2b05ca54c097948e879c).
Both paths check the four input digests. No upstream source is redistributed.

The native executable compiles the unchanged test files with a recording
wrapper around the real parser. It initializes unused automatic and allocated
token storage to zero so those bytes have deterministic values. The wrapper
records each call's input length, bytes, token capacity, token pointer
presence, parser state and result. Only the native test process uses a
variadic assertion helper. The guest receives the complete parser and a
typed buffer adapter as one unedited Clang module. The adapter places
the three 32-bit state fields before the input, then pads the token array
to a four-byte boundary. It requires a little-endian ABI.

The driver compiles the emitted Rust with warnings denied. Every replay starts
with the original parser state and token storage. It checks the return bits
and the entire resulting buffer including unchanged input, parser position,
token metadata and unused bytes. This exercises incremental parsing, retries
after insufficient token capacity, count-only calls and malformed input.
It verifies the calls in isolation. It does not translate the native
assertion harness or claim compatibility with every JSON implementation.

On Linux x86-64 with Clang 19, all 16 upstream tests passed in each
configuration. At -O0 all 430 calls matched. Default and parent-link builds
each supplied 92 calls. Strict and strict with parent links supplied 123 each.

The same four configurations also matched all 430 calls at -Os.
Together the eight emitted modules passed 860 record replays. The
optimized builds use dynamic indexing of token records. These numbers
refer to the parser invocations in the upstream suite, including repeated
calls on partial input, and do not count distinct JSON documents.

## Direct C calls

Run `bash scripts/compat-jsmn-abi.sh` to replay the same native fixtures
through the [generated C interface](compat-jsmn-abi.md). This second
regression compiles `jsmn.h` directly and calls `remelt_region_call_jsmn_parse`
with offsets for the parser, JSON input and tokens. Count-only calls use
the null sentinel. Both default and optimized Remelt builds run at each
Clang level.
