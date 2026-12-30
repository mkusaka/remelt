# Scalar exceptions in linked Clang C++ modules

The supported Itanium ABI subset allows multiple scalar exception
descriptors per linked module. Calls to `__cxa_throw` use a declared descriptor
and a null destructor. Remelt checks the requested guest allocation size
and the descriptors used in typed catches and type-ID queries. For LP64
Clang targets the accepted payloads are

| Bytes | Type |
| ---: | --- |
| 1 | `bool`, `char`, `signed char`, `unsigned char` |
| 2 | `short`, `unsigned short` |
| 4 | `int`, `unsigned int`, `float` |
| 8 | `long`, `unsigned long`, `long long`, `unsigned long long`, `double`, `const char *` |

Clang's named enum types are distinct from each other and from
their underlying integers. The frontend checks the enum type-info table,
the length-prefixed name, both COMDAT declarations and the descriptor
layout. Each enum gets a free non-pointer selector from 1 through 14.
Modules requiring more selectors fail before execution. The type-info
record carries no integer width, so allocation, a direct integer store
and the throw must share a block. The allocation must match the store
and all throws of that enum must agree on the width. Namespace-qualified
names retain their full Itanium encoding. The frontend accepts up to eight
length-prefixed ASCII components of at most 128 bytes each and a total
encoded length of 240 bytes. Local and anonymous enums, template
encodings, substitutions and general class type-info are excluded.
The [enum test](../tests/exception_enums.rs) compares five enums and
signed and unsigned `long long` with native Clang at -O0 and -O2.
Six types carry the same 64-bit value but select different catches,
including `app::cache::Error` and `app::store::Error`. An inner handler
catches the cache enum and signed `long long` by reference, records
the address, updates the payload and rethrows. The outer handler checks
both the address and the updated high bits. The store enum and unsigned
`long long` must bypass the inner handler. Each return must leave the
generated instance with no live bytes, allocation slots, heap or stack
entries, or pending exception.

For a by-value `const char *` catch the runtime loads the pointer from
the eight-byte exception allocation. A scalar catch receives the
address of its object even when the scalar and pointer have the same
width. End-catch and rethrow keep using the original allocation.
The native test at -O0 and -O2 mixes string literals and typed null
pointers with `long long`, `double` and `int`. It exercises rethrow,
a local throw and the catch-all path. On x86-64 GNU/Linux the frontend
also recognizes Clang's `const char *&` binding through the 32-byte
unwind header immediately after begin-catch. Updating the reference
before rethrow changes the pointer seen by the outer catch. The test
rejects a different header offset and a different target. The subset excludes
`std::nullptr_t` and pointer conversions.

The [payload test](../tests/exception_types.rs) compiles the
14 arithmetic cases separately, then compares 128 inputs with a linked native driver
and both execution engines before and after optimization. Each case can
throw from a local invoke or from a callee. A second native test mixes
`int` and `double` payloads in the same module at -O0 and -O2, checking
a skipped handler, a multi-clause handler, a trailing catch-all and
rethrow after updating the caught object by reference. The same test
exercises all 15 descriptors on a single landing pad. Each handler adds
a distinct offset so that dispatch errors between equal-width payloads
remain observable. The generated driver checks after every successful
return that no pending exception, guest bytes, allocation slots or stack
entries survive in this fixture. A final uncaught exception closes the
instance, and a subsequent call must fail.

A throwing callee can be reached through ordinary calls and
local `invoke` instructions. A callback invoke checks the same bounded
set of matching signatures and guest function tokens as an ordinary
indirect call. An invalid token traps before entering the callee and
cannot reach the handler. Invoking `__cxa_throw` directly transfers
control to the current frame’s unwind successor. On a normal return, the invoke result is
defined on its normal edge only. The frontend checks this using a virtual
edge in the dominance graph, including uses in phi nodes.

Raising an exception restores each exited frame's stack mark and passes the
guest pointer to the nearest saved unwind successor. A landing pad must be
the first non-phi instruction in that block, which can only be entered on
an unwind edge. Its `{ ptr, i32 }` value carries the object and a selector
that identifies a matching scalar type, zero for cleanup or 16 for a
trailing catch-all. Each tagged allocation retains its type across
cleanup and rethrow. Throw checks the allocation size against the
descriptor. A nonmatching catch without cleanup leaves the exception
pending and continues unwinding. The [selector check](../proofs/unwind.py)
compares the runtime bit test to 15 explicit type comparisons across
every 16-bit catch mask, including cleanup, catch-all and propagation
fallbacks. It requires counterexamples for a shifted mask and a dropped
fallback. A cleanup
may update guest memory before `resume` propagates the object to the next
handler. A matching handler uses a begin/end catch pair to read and release the
object. Forward branches can share the same end-catch block when each
predecessor forwards the identical object, or split a shared begin-catch
into separate end-catch blocks. An invoke inside a catch can raise a
second exception. Both its normal successor and its cleanup must close
the original catch. For a direct throw only the cleanup can execute.
The replacement object remains live across the release of the first.
When the outer handler is in the same function, its clauses may appear
on that cleanup. A landing pad without cleanup must include a trailing
catch-all and every forward branch must reach a new begin-catch.
The native test covers local replacement, a modified object rethrown
to a typed catch and a rethrow to a catch-all.
A bare C++ `throw;`
may instead call `__cxa_rethrow` by invoke, with a forward cleanup. Several
rethrow paths can share an end-catch block if every predecessor belongs
to those cleanups. The end-catch call leaves the guest
object live for the next handler. An uncaught exception
reports an error at the module boundary. Traps and execution limits bypass
handlers. No host exception or Rust panic implements this control flow.

This subset assumes well-defined compiler-generated ABI calls. It excludes
class hierarchies, object destructors on exception payloads, filters,
arbitrary cross-block catch lifetimes, foreign callbacks and nested Windows
funclets.
The separate normal-edge-only path for nonthrowing C cleanup modules remains
in place. See [the frontend](frontend.md) for other restrictions.

Run `cargo test --locked --test exceptions` with Clang++ 19, mold and rustc.
The test compiles unchanged C++ at six optimization levels and links each
LLVM module with a native driver. For each level, 256 signed inputs exercise
a same-frame throw, both catch forms, an intermediate call, a destructor,
repeated catches in a loop and two calls sharing a handler. The Itanium
and MSVC builds update guest memory and the caught integer in an
intermediate catch before rethrowing. The interpreter and generated Rust are each compared
against native output before and after Remelt optimization. Generated code
reuses one instance across the calls. The [opcode probe](../tests/throws.ll)
also checks that cleanup writes are visible to the outer handler.

## Windows x64

The MSVC frontend accepts a linked module with the Clang 19 four-byte
`int` [descriptor](../src/msvc-int.ll), the x64 Windows MSVC triple
and `__CxxFrameHandler3`. It copies the thrown value out of stack
storage before any frame is released. A root-level `cleanuppad` may
change guest state and use `cleanupret` to continue unwinding to the
caller. A root-level `catchswitch` selects one handler. Its `catchpad`
copies a by-value integer into a local integer slot, stores the guest
address into a local pointer slot for a reference or discards the value
for an unnamed integer, unnamed integer reference or catch-all handler. The object remains live
until the matching catch return. A matching `catchret` branches out of
that block. A handler can instead rethrow via the two-null
`_CxxThrowException` call. It must be a non-returning call followed by
`unreachable`, with exactly the current catchpad token in its funclet
bundle. The next handler receives the same object, including any
writes through a reference. A new integer throw from the handler uses
a separate local integer slot and the checked integer descriptor.
The guest copies that value before releasing the previous object.
These operations share the guest dispatch and cleanup logic described
above. A cleanup may call a direct, local complete-object destructor
for a simple class name. Both call and definition require a `nounwind`
attribute group. The call inside a cleanup must carry exactly the current
pad's `funclet` token. Other operand bundles, nested pads,
nonlocal catch bindings and arbitrary runtime type metadata remain outside this subset.

On Linux, the exception test also compiles the same C++ source for MSVC
at six optimization levels. Clang-CL mode uses `/EHs` with `/Od`, `/O1`, `/O2`
and `/Ox` to permit exception propagation through the C linkage wrappers.
Each configuration compares eight entry points in both engines to a
native Linux build of that source. This cross-target comparison assumes the same
defined integer behavior. The Windows x64 portability job runs the
[contract test](../tests/contract.rs) on a dedicated funclet fixture
and links its original LLVM module with Clang++ on Windows. It compares
100 native calls with both generated Rust modes. The inner catch updates
37 to 40 by reference and rethrows. A second catch replaces that
exception with 42. A cleanup stores 5, so the outer handler must return 47.

## Bounded dispatch model

Run `python3 -B proofs/unwind.py z3` from the repository root with
Z3 4.16.0. The [check](../proofs/unwind.py) reads the depth guard and
checks the shape of the emitted unwind loop, recursive interpreter,
frame setup and stack restoration. It unrolls the projected dispatch
loop over every possible caller depth up to 63, with arbitrary handler
presence, landing targets and nondecreasing entry marks.

The recursive specification picks the deepest suspended invoke and its
saved stack boundary. The callee's entry mark is that boundary. Popping
first restores the exiting frame's stack, then checks the suspended
parent's handler. The solver checks that both projections select the same
owner, target and restored depth. It also checks uncaught propagation
and root restoration on the generated side. There are three satisfiable
negative controls, for an incorrect mark, missed handler and wrong target.

The model assumes well-formed frames and faithful stack truncation. It
does not establish the source-to-model correspondence, object lifetimes,
destructor behavior, instruction semantics or full compiler correctness.
The [split dispatch test](../tests/generated.rs) exercises real generated
code at the depth limit, including a depth trap that must bypass a handler.

The [unwind checks](../proofs/unwind.py) model the enum tag search with
an arbitrary 16-bit occupancy mask. One insertion must pick the lowest
free bit among tags 1 through 14 or report exhaustion. The checks exclude
the cleanup and string-pointer tags and exercise three incorrect search
variants. This property concerns allocation of type identifiers. Parsing
the descriptor and inferring its payload width are tested separately.

For the two nested enum types and both `long long` types, a second
bit-vector query checks the inner and outer catches with arbitrary
occupied tags and space for both enums. Its negative controls reuse
an enum tag, swap signedness in the inner mask or change the tag on
rethrow. Source checks guard the rethrow and end-catch transitions.
The model assumes the object survives rethrow. The native comparison
tests that assumption and checks release after the final catch.
