# Checked C exports on Linux

Use the C ABI output mode to call translated functions from C
without a Rust caller, a host pointer or an unsafe Rust block. The generated
header is the interface contract. Original C prototypes must be adapted to
the additional fuel argument and the checked result.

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
out-of-memory conditions or panics. Each invocation starts with fresh
guest state and has the same resource model as the generated Rust API.

LLVM integers are signless. The C representation is the smallest unsigned
fixed-width integer of 8, 16, 32 or 64 bits that fits. Only the low IR bits
are significant. For example, pass a signed i32 value by converting it to
`uint32_t`. Float and double use their native C types and cross the internal
Rust dispatch boundary as IEEE bits. An eligible input has a fixed scalar
signature, an ASCII alphanumeric or underscore name and default calling
convention. A void return is permitted. Private, internal, hidden,
available-externally, variadic and fastcc signatures are skipped.
A single leading pointer uses the buffer API below. Other pointer
signatures, including pointer returns, are skipped.
Use `exports.txt` to review the complete list. Emission fails when there
are no eligible functions. Synthesized helpers are never appended to it.

This interface does not preserve the original exported symbol names, native
pointer layouts, callbacks, shared state or variadic ABI. It does not allow
an LLVM module to call arbitrary host functions. The [input restrictions](frontend.md)
and [security policy](../SECURITY.md) still apply.

## Checked byte buffers

For an eligible definition taking one pointer first and only scalar
arguments after it, the checked API exports `remelt_buffer_call_NAME`.
Pass a fuel budget, a staging handle and the trailing scalars. Only the
handle crosses the C boundary. The guest sees a fresh allocation with a
copy of the staged bytes. A successful call replaces the staged bytes with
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
`remelt_buffer_new` returns zero on failure, including an occupied slot.
Read returns a byte as an integer or -1 on error. Write and free return
`REMELT_OK` or `REMELT_TRAP`. Handles are unique within a process and
valid only on the creating thread until freed or thread exit. Invalid
handles, stale handles and out-of-bounds accesses fail. Handles are not
secrets or an isolation mechanism between callers sharing a thread.
A staging area consumes host memory in addition to the guest memory
limit. Budget two fuel units per byte for the guest copies in addition to
the function itself. Host-side staging operations run outside guest fuel.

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

The same script checks a two-byte staging slot with arbitrary byte and
u64 index, including failed writes, preservation of the other byte, release
and rejection of the old handle after reallocation. This harness invokes
the generated slot implementation directly. Kani models atomics
sequentially and cannot register pthread TLS. The native pthread test
covers cross-thread behavior separately.
