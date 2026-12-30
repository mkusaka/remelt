# Checked C exports on Linux

Use the C ABI output mode to call translated functions from C
without a Rust caller, a host pointer or an unsafe Rust block. The generated
header is the interface contract. Original C prototypes must be adapted to
the additional fuel argument and the checked result. For automatic adaptation
from a trusted original C header and byte counts, see the
[typed wrapper generator](c-bindings.md).

## Build and link

On x86-64 Linux, install Rust 2024, Python 3, GNU binutils, Clang and mold.
Use a trusted module and a new output directory. From the repository root
with the Remelt executable on PATH, run

```sh
remelt emit examples/triangular.ll --emit c-abi --opt -o generated
python3 generated/build.py
cat > consumer.c <<'C'
#include "remelt.h"
#include <stdio.h>
#include <inttypes.h>
int main(void) {
    struct remelt_result_triangular r = remelt_call_triangular(1000, 10);
    if (r.status != REMELT_OK) return 1;
    printf("%" PRIu64 "\n", r.value);
    return r.value != 55;
}
C
clang -std=c11 -fuse-ld=mold -Igenerated consumer.c generated/libremelt.a \
    -pthread -ldl -lm -o consumer
./consumer
```

This prints `55`. The generated `build.py` builds the archive once and
refuses to overwrite it. Use a fresh directory for a new generation.
For multiple translation units, supply `--link` before generating one
package. Use one package per final executable, since packages share
a header guard, runtime and exported name convention.

## Linking a shared library

To produce both the static archive and a Linux shared library, use
`--shared` on the **first** build of a fresh package. With the same
consumer and translation as above, run

```sh
python3 generated/build.py --shared
clang -std=c11 -fuse-ld=mold -Igenerated consumer.c -Lgenerated -lremelt \
    -Wl,-rpath,'$ORIGIN/generated' -o consumer
./consumer
```

Store the matching `libremelt.so` beside the generated headers in a trusted
deployment directory. The SONAME is fixed. Do not mix builds, load more
than one package in a process or unload the library during use. Select
Clang with `CLANG` if needed. The build pairs each public C declaration
with a verified Rust bridge symbol and compiles C forwarders. A linker
version script hides all other definitions. The build compares the ELF
dynamic exports against the selected symbols before publishing either
library. Combine `--shared` with `--native` and/or `--sessions` to expose
the same optional APIs from both libraries.

## Compare one call inside Docker

With the [Linux container launcher](../SECURITY.md#compilation-and-differential-execution-in-a-container)
and a release CLI available, run

```sh
bash scripts/container-compile.sh verify-c examples/triangular.ll triangular 100
```

The [comparison helper](../scripts/verify-c-call.py) validates the
selected declaration against the generated header. It accepts integer
arguments as decimal u64 values and requires an integer or void result.
It checks the unoptimized interpreter against all three C scalar entry
points, each starting with fresh guest state. The expected output above
is `5050`. A void result prints `0`. Traps or mismatches fail the command.
The temporary archive, C application and executable remain inside the
container. This check does not exercise persistent state across calls,
buffer calls, floating-point signatures or arbitrary C applications.
See the [external consumer](consumer-check.md) for state and buffer checks.

## Stateful checked scalar calls

Build a fresh package with `python3 generated/build.py --sessions` and
include `remelt_sessions.h`. The flag can be combined with `--native`.
At least one scalar export is required. Each session owns one generated
[Instance](instances.md), retaining the guest globals and heap across
successful calls. The first call pays for global initialization. Every
call receives a new fuel budget.

For a function `uint32_t advance(uint32_t step)` that adds to a static
counter initialized to seven and returns its new value, a caller can use

```c
#include "remelt_sessions.h"
int example(void) {
    uint64_t id = remelt_session_new();
    if (!id) return 1;
    struct remelt_result_advance a = remelt_session_call_advance(id, 1000, 3);
    struct remelt_result_advance b = remelt_session_call_advance(id, 1000, 2);
    uint32_t released = remelt_session_free(id);
    return a.status || b.status || released || a.value != 10 || b.value != 12;
}
```

A thread may hold one session and one independent staging buffer. A
shared counter prevents ID reuse or collisions between kinds. Creation
returns zero if the slot is occupied or issuance is exhausted. Invalid
IDs, including buffer handles and foreign-thread IDs, return
`REMELT_TRAP` without running the guest or closing another session.

**A guest error permanently closes the instance**, including fuel
exhaustion. Further calls return `REMELT_TRAP`. Release the token with
`remelt_session_free` even after failure. It returns `REMELT_OK` once
and `REMELT_TRAP` for stale tokens. Thread exit also drops the slot.
Ordinary checked calls, direct calls and buffer calls keep their fresh
state semantics. There are no session exports for pointer signatures.

## Direct scalar calls

When the host cannot pass a budget or inspect a status, build a fresh
package with `python3 generated/build.py --native`. The checked functions
remain available. This opt-in adds `remelt_native_NAME` symbols, declared
in `remelt_native.h`, that accept the scalar arguments alone and return
the scalar directly, or `void`. Each call has a fixed one-million-unit
budget. **Any guest trap, including fuel exhaustion, aborts the entire
host process.** Use the checked interface for fallible or unbounded work.

The optional `remelt_aliases.h` includes the native declarations and
defines one `REMELT_SYMBOL_NAME` macro for each prefixed direct symbol.
The caller explicitly chooses which names to map. For example, the
following binds a matching existing name inside a single translation unit.

```c
#include "remelt_aliases.h"
#define triangular REMELT_SYMBOL_triangular
uint64_t example(void) {
    return triangular(10);
}
#undef triangular
```

The linker never receives an unprefixed symbol from the IR. Recompile
consumers with matching prototypes. Signed types and C integer promotions
cannot always be recovered from signless IR. The generated unsigned types
are authoritative. These aliases do not make incompatible declarations safe.

## Checked boundary

Each eligible scalar definition has a symbol `remelt_call_NAME`. The first
argument is a `uint64_t` fuel budget, followed by values in IR order.
The result is a `struct remelt_result_NAME` returned by value. It has
a `uint32_t status` and, for non-void results, a `value` field.

| Status | Meaning |
| --- | --- |
| `REMELT_OK` (0) | Read the return value, if any |
| `REMELT_OUT_OF_FUEL` (1) | Insufficient guest budget |
| `REMELT_TRAP` (2) | Other guest error |

On errors the value field, if present, is zero. Check status before use.
The statuses cover errors returned by Remelt. They do not contain host
out-of-memory conditions or panics. Each ordinary invocation starts with fresh
guest state and has the same resource model as the generated Rust API.

LLVM integers are signless. The C representation is the smallest unsigned
fixed-width integer of 8, 16, 32 or 64 bits that fits. Only the low IR bits
are significant. For example, pass a signed i32 value by converting it to
`uint32_t`. Float and double use their native C types and cross the internal
Rust dispatch boundary as IEEE bits. An eligible input has a fixed
signature, an ASCII alphanumeric or underscore name and default calling
convention. A void return is permitted. Private, internal, hidden,
available-externally, variadic and fastcc signatures are skipped.
One pointer argument and a scalar or void return use the buffer API below.
Two or more pointer arguments, or a pointer return with at least one
pointer argument, use the shared region API. Pointer returns without a
pointer argument and non-default address spaces are skipped.
Use `exports.txt` for the primary symbols and the generated headers for
additional entry points. Emission fails when there
are no eligible functions. Synthesized helpers are never appended to it.

This interface does not preserve the original exported symbol names, native
pointer layouts, callbacks, cross-thread shared state or variadic ABI. It does not allow
an LLVM module to call arbitrary host functions. The [input restrictions](frontend.md)
and [security policy](../SECURITY.md) still apply.

## Calling with bounded C arrays

Include `remelt_host.h` from a newly generated package. The archive
builder exports the wire calls in the default build. A C or C++ caller
uses `remelt_host_call_NAME(fuel, ...)`. The parameter order is the
original order. Replace each pointer with one of the following descriptors.

| Constructor | Meaning |
| --- | --- |
| `remelt_input(base, length, offset)` | An initialized input array. A changed output byte traps the call. |
| `remelt_inout(base, length, offset)` | An initialized array that may be updated on success. |
| `remelt_null()` | A guest null pointer. |

Lengths and offsets are in bytes. The caller must supply live storage
of the stated size, writable for in/out arrays. C cannot infer or validate
the accessible extent of a non-null address. Use ordinary array storage
with exclusive access for the duration of the call. These helpers are
not async-signal-safe. The C object must not contain host addresses that
the guest expects to dereference. No host pointers cross into Rust.

For a translated `uint8_t *shift_bytes(uint8_t *, const uint8_t *, uint64_t)`
that returns the destination of a memmove, a caller can use

```c
#include "remelt_host.h"
int example(void) {
    uint8_t bytes[] = {1, 2, 3, 4};
    struct remelt_host_pointer r = remelt_host_call_shift_bytes(
        1000, remelt_inout(bytes, sizeof bytes, 1),
        remelt_inout(bytes, sizeof bytes, 0), 3);
    return r.status || r.value != bytes + 1 ||
           bytes[0] != 1 || bytes[1] != 1 || bytes[2] != 2 || bytes[3] != 3;
}
```

For aliasing arguments describe the same base, length and access mode
with different offsets. Do not describe overlapping subarrays as
separate objects. The wrapper rejects observed overlaps and inconsistent
descriptors. It uses the Linux flat address model for this check. Two
independent arrays become separate guest allocations. A guest cannot
reach the next allocation by incrementing the offset of the first.
One-past offsets may be formed but cannot be dereferenced. Use a
non-null base for a non-null empty array. The interface preserves alias
relationships within one object, not placement or ordering across
different objects.

Scalar and void calls return the usual checked result. Pointer calls
return `struct remelt_host_pointer` containing a status and a
`const uint8_t *value`. Only null or an address through one-past a
supplied array is accepted. Compare the result with the caller's array
addresses. The returned pointer has the caller's original lifetime.
An invalid result, uninitialized output byte, input-only final content
change, guest trap or exhausted guest budget prevents all output copies.
Input-only validation checks final content. It does not prohibit temporary
guest writes that are restored before return.

The wrapper acquires the thread's single staging handle for the duration
of the call and releases it on every return path. A live handle causes
a trap without disturbing the existing data. The combined distinct
extent limit is 16 MiB and guest initialization and stack allocations
also need memory. Each distinct byte costs one input and one output
fuel unit. C-side copying is outside fuel. Host adapters start with
fresh guest state. The lower-level handle API below remains available
for repeated operations on one staged region.

`remelt_span_call_NAME` is the internal by-value bridge used by the
inline wrappers. Its wire representation is not a public C prototype
for the original function. Two separate arrays need different guest
IDs even in small leaf functions, so this package uses the general
memory implementation for memory-bearing modules. Register-only
programs keep virtual tokens and the same validation and transfer
charges. Use the [native differential test](../tests/abi.rs) to exercise
argument positions, multiple allocations, aliases, null, one-past
and rejected transfers with both Clang optimization levels.

## Checked byte buffers

For a single pointer argument, otherwise scalar arguments and a scalar or
void return, the checked API exports `remelt_buffer_call_NAME`. Pass a fuel
budget followed by the original arguments in order, replacing the pointer
with its staging handle. For example, [zlib Adler-32](compat-abi.md) takes
`(fuel, seed, handle, length)`. The generated wrapper selects the correct
[guest pointer index](compatibility.md) automatically. The guest sees a
fresh allocation with a copy of the staged bytes. A successful call replaces the staged bytes with
the result. Any trap, including fuel exhaustion during copy-back, leaves
them unchanged. The host must supply any length argument explicitly.
There is no direct native alias for these calls.

For example, for `uint8_t update(uint8_t *p, uint64_t i)` that increments
byte zero and flips the high bit of byte `i`, a C consumer can use

```c
#include "remelt.h"
int example(void) {
    uint64_t id = remelt_buffer_new(2);
    if (!id) return -1;
    int result = -1;
    if (remelt_buffer_write(id, 0, 41) == REMELT_OK &&
        remelt_buffer_call_update(1000, id, 1).status == REMELT_OK)
        result = remelt_buffer_read(id, 0);
    remelt_buffer_free(id);
    return result; /* 42 on success */
}
```

Each thread can own one zero-filled staging area of up to 16 MiB.
Requests of at most sixteen bytes use inline storage, with bounds based
on the requested length. Larger requests use a heap buffer. Reacquiring
a slot initializes the new area and invalidates the old handle. See
[record results](compat-records.md) for measurements and scope.
`remelt_buffer_new` returns zero on failure, including an occupied slot.
Read returns a byte as an integer or -1 on error. Write and free return
`REMELT_OK` or `REMELT_TRAP`. Handles are unique within a process and
valid only on the creating thread until freed or thread exit. Invalid
handles, stale handles and out-of-bounds accesses fail. Handles are not
secrets or an isolation mechanism between callers sharing a thread.
A staging area consumes host memory in addition to the guest memory
limit. Budget two fuel units per byte for the guest copies in addition to
the function itself. Eligible read-only calls use a fixed-arity borrowed
view of the staging area and retain the same transfer charges. Host-side staging operations run outside guest fuel.

### Bulk transfers

The generated header supplies two inline functions that group up to eight
bytes per Rust call. An example using the same `update` definition follows.

```c
#include "remelt.h"
int bulk_example(void) {
    uint8_t bytes[35] = {41};
    uint64_t id = remelt_buffer_new(sizeof bytes);
    if (!id) return 1;
    int failed =
        remelt_buffer_copy_in(id, 0, bytes, sizeof bytes) != REMELT_OK ||
        remelt_buffer_call_update(1000, id, 34).status != REMELT_OK ||
        remelt_buffer_copy_out(id, 0, bytes, sizeof bytes) != REMELT_OK;
    remelt_buffer_free(id);
    return failed || bytes[0] != 42 || bytes[34] != 128;
}
```

The second argument is the offset in staging storage. Supply a valid host
array with at least the requested readable or writable bytes. These
helpers check the whole staging range before transferring anything.
They accept a null host pointer only for a zero-length transfer at a valid
position, including one past the final byte. Host pointers stay inside C.
The helpers cannot check the extent or validity of a non-null C pointer.

For other host languages, `remelt_buffer_size` returns the size in bytes or
`UINT64_MAX` for an invalid handle. `remelt_buffer_store` and
`remelt_buffer_load` take a byte count from 1 through 8. The low byte of
the word corresponds to the first byte at the given offset. The store
ignores unused high bits. Load returns a status and a zero-extended value,
or a trap status and zero on error. Invalid stores leave the slot unchanged.

### Pointer arguments and results in one byte region

Functions taking two or more pointers and functions taking a single
pointer and returning a pointer export `remelt_region_call_NAME`.
Supply a fuel budget, one staging handle, then all original arguments
in declaration order. Replace each pointer with its unsigned 64-bit byte
offset in the staged region. In the header `offsetN` refers to argument
index `N`, starting at zero. Scalars keep their usual types. The C
wrapper builds the Rust `RegionArg` list from the validated signature.

For example, compare two three-byte strings with a translated `memcmp`.

```c
#include "remelt.h"
int example(void) {
    uint8_t data[] = { 'c', 'a', 't', 'c', 'a', 't' };
    uint64_t id = remelt_buffer_new(sizeof data);
    if (!id) return 1;
    int failed = 1;
    if (remelt_buffer_copy_in(id, 0, data, sizeof data) == REMELT_OK) {
        struct remelt_result_memcmp result =
            remelt_region_call_memcmp(10000, id, 0, 3, 3);
        failed = result.status != REMELT_OK || result.value != 0;
    }
    remelt_buffer_free(id);
    return failed;
}
```

Offsets share one guest allocation. Equal offsets alias and overlapping
ranges are permitted when the original function allows them. A write is
visible to later reads through aliases in that invocation. The entire
region commits on success. A trap after a partial write preserves the
original staging area. An offset equal to the region length can be
formed but cannot be dereferenced. Offset zero means the first byte.

Use `REMELT_REGION_NULL` (`UINT64_MAX`) for a null guest pointer when
the original function permits null. The wrapper maps this sentinel to
`RegionArg::Null` only in a pointer argument of a region call. Other
offsets larger than the staging area fail, including `UINT64_MAX - 1`.
Use `RegionArg::Null` explicitly in generated Rust. Passing
`RegionArg::Offset(u64::MAX)` is invalid. Scalar values, staging handles,
byte accessors and `remelt_buffer_call_NAME` keep their existing semantics.
Even an all-null call requires a live staging handle. Dereferencing a
null guest pointer traps without committing writes.

For a pointer return, check `status == REMELT_OK` before using `value`.
The returned `uint64_t` is a byte offset in the staged region (including
one-past) or `REMELT_REGION_NULL`. For example, a successful
`remelt_region_call_memmove(fuel, id, dst, src, n)` returns `dst`.
You can pass this offset into another region call using the same handle.
A return outside the region, including a pointer into a guest global,
traps before committing any writes. Never cast a result to a host pointer.

The region represents one allocation. The caller remains responsible
for lengths, object layout and non-aliasing promises
made by the original C function. As with buffer calls, budget
two fuel units per byte of the whole region plus guest execution.
[Read-only region calls](region-performance.md) can skip the physical
copies while retaining both charges. Use `bash scripts/compat-regions.sh --bench`
to time comparisons, writes and C staging transfers separately.

The [upstream regression](../scripts/compat-regions.sh) links three
unmodified musl translation units, `memcmp.c`, `strncmp.c` and `memmove.c`, at
revision [0784374](https://github.com/ifduyue/musl/tree/0784374d561435f7c787a555aeab8ede699ed298/src/string).
Run `bash scripts/compat-regions.sh` with the Linux tools above plus
`llvm-link` and curl. Set `MUSL_MEMCMP_SOURCE`, `MUSL_STRNCMP_SOURCE`
and `MUSL_MEMMOVE_SOURCE` to matching local files for offline replay.
Set `REMELT` to a trusted extracted CLI to exercise that artifact.
SHA-256 checks precede compilation.
The native objects alone receive renamed symbols to avoid replacing the
host libc. No source adapter or hand-edited LLVM IR is involved.

On Linux x86-64 with Clang 19.1.7, Ohm 1.100.0-18 and mold 2.37.1,
`memcmp` and `strncmp` matched their native implementations for 69,891 cases
each at each of `-O0` and `-O2`. The cases include all one-byte pairs,
identical and overlapping ranges, and differences at every position of
lengths up to 64 bytes. The `memmove` regression checks 2,276 return offsets
and complete output regions at each optimization level, including overlapping
moves in both directions and a zero-length copy at one-past. At `-O2`,
copying four bytes from offset 1 to offset 2 exercises a temporary
negative displacement in Clang 19's vector loop. The first GEP computes
`src - 3` and a later GEP brings the address back into range before
the load. This case previously trapped during address calculation.

The [C integration tests](../tests/abi.rs) also exercise three pointers
with an intervening scalar, alias-visible
writes, rollback after a failed read or an out-of-region pointer return,
null pointer round trips and pointer equality with a floating result.
These tests do not establish compatibility with arbitrary libc routines
or multiple independent allocations.

## Why the archive builder is needed

The code generator emits `extern "C"` wrappers with `repr(C)` results.
It selects the fixed-arity Rust entry where available and otherwise uses
the standard dispatcher. Rust 2024 treats unmangled export attributes as
unsafe. The builder compiles with `-Funsafe-code`, keeps the wrappers with
`-Clink-dead-code=yes` and requests Rust v0 symbol mangling. It identifies
each numeric bridge with GNU `nm`, renames its symbol using `objcopy`, then
checks every expected C name before installing the archive. Only the
generated header's functions are supported. A change to rustc symbol
layout can require a builder update. Keeping code reachable for this
step increases archive size, so measure the linked executable separately.

[The Linux integration test](../tests/abi.rs) compiles unchanged Clang
output at `-O0` and `-O2`, using Remelt optimization for the latter. It
links a C11 caller with the native source and translated archive, checks
1,536 integer results against C and checks float, double, negative zero,
void, division traps and fuel exhaustion. It tests buffer mutation,
rollback, stale handles, bounds and cross-thread rejection. The optimized fixture also
checks native calls, a function pointer via the alias header and SIGABRT
on a trap in a child process. Local runs passed with Clang
19, mold and both Ohm rustc 1.100.0-dev and official rustc 1.100.1.
These cases exercise the host ABI. They are not a proof for every platform.

## Model checking

Run `bash scripts/prove-abi.sh` with the documented Kani toolchain.
The harness calls the emitted checked Rust wrappers on arbitrary byte
operands, binary32 payload bits and u64 fuel. It checks wrapping addition,
floating sign inversion and unsigned division, including error precedence
and zero output on traps. It reasons about the Rust bodies, leaving C
layout, calling convention, linker renaming and process abort behavior
to the integration tests.

The `abi_null_sentinel` harness checks the emitted region conversion using
every u64 offset and size with a fixed guest allocation ID of one.
It checks that only the sentinel maps to null, valid offsets and null
round-trip through result conversion, out-of-range offsets fail and scalar
values remain unchanged. This checks the conversions independently of TLS.

The same script checks a two-byte staging slot with arbitrary byte and
u64 index, including failed writes, preservation of the other byte, release
and rejection of the old handle after reallocation. This harness invokes
the generated slot implementation directly. Kani models atomics
sequentially and cannot register pthread TLS. The native pthread test
covers cross-thread behavior separately.


A separate harness checks the word operations on an eight-byte slot for all
u64 offsets and input words and all u8 counts. It checks little-endian
packing, zero extension, range rejection and preservation of bytes outside
the written region. The C integration test exercises unaligned arrays,
all transfer lengths from zero through 33, partial final words, null and
oversized requests, and a guest update spanning a 35-byte array.
[The Loom models](loom.md) cover competing issuers and slot lifetimes.

### C helper verification

Run `bash scripts/prove-c-buffer.sh` after setting up Kani 0.69.0. The
script locates its bundled CBMC 6.11.0 executable or uses the `CBMC`
environment variable. It emits a fresh header, then compiles its actual
inline copy functions against independent C models of the word operations.
A nine-byte staging area exercises a full word and a partial word.
Handle, offset, transfer length, null selection and all input bytes are
symbolic. The harness checks range and null handling, return status, staged
contents, round trips, untouched bytes and memory safety. The run requires
all 63 expected properties, including loop unwinding assertions. A temporary
one-bit mutation must fail exactly the staging and round-trip assertions.

This check covers a nine-byte model with initially zero staging and a
fixed output sentinel. It does not establish arbitrary-length correctness
or validate pointers to undersized host objects. The Rust implementation
is checked separately with Kani. Native calls check ABI integration.


### Session verification

The ABI Kani suite checks the generated session slot and a pure instance
for arbitrary byte division operands and fuel. It verifies that addition
can follow successful division, a trap prevents subsequent calls and
release allows a fresh ID and successful call. A native C consumer tests
a persistent static counter, foreign-thread rejection, a simultaneous
buffer handle, stale IDs, trap closure and independent ordinary calls.
Loom exercises host slot ownership using a tracked stand-in for the guest.
