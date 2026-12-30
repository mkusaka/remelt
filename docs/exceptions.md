# Integer exceptions in linked Clang C++ modules

The supported Itanium ABI subset uses a four-byte guest allocation for each
thrown `int`. A direct call to `__cxa_throw` names `@_ZTIi` and a null
destructor. A throwing callee can be reached through ordinary calls and
direct local `invoke` instructions. Invoking `__cxa_throw` directly transfers
control to the current frame’s unwind successor. On a normal return, the invoke result is
defined on its normal edge only. The frontend checks this using a virtual
edge in the dominance graph, including uses in phi nodes.

Raising an exception restores each exited frame's stack mark and passes the
guest pointer to the nearest saved unwind successor. A landing pad must be
the first non-phi instruction in that block, which can only be entered on
an unwind edge. Its `{ ptr, i32 }` value carries the object and a selector
of zero for cleanup or one for the single supported catch type. A cleanup
may update guest memory before `resume` propagates the object to the next
handler. Matching `catch (int)` and `catch (...)` handlers use a same-block
begin/end catch pair to read and release the object. An uncaught exception
reports an error at the module boundary. Traps and execution limits bypass
handlers. No host exception or Rust panic implements this control flow.

This subset assumes well-defined compiler-generated ABI calls. It excludes
other thrown types, object destructors on exception payloads, filters,
rethrow within an active catch, indirect invokes and nested Windows funclets.
The separate normal-edge-only path for nonthrowing C cleanup modules remains
in place. See [the frontend](frontend.md) for other restrictions.

Run `cargo test --locked --test exceptions` with Clang++ 19, mold and rustc.
The test compiles unchanged C++ at six optimization levels and links each
LLVM module with a native driver. For each level, 256 signed inputs exercise
a same-frame throw, both catch forms, an intermediate call, a destructor,
repeated catches in a loop and two calls sharing a handler. The interpreter and generated Rust are each compared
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
copies the integer to a by-value destination or discards it for a
catch-all handler. A matching `catchret` branches out of that block.
These operations share the guest dispatch and cleanup logic described
above. Nested pads, catch by reference, arbitrary runtime type metadata
and funclet operand bundles are outside the subset.

On Linux, the exception test also compiles the same C++ source for MSVC
at five optimized levels. Clang-CL mode uses `/EHs` with `/O1`, `/O2`
and `/Ox` to permit exception propagation through the C linkage wrappers.
Each configuration compares five entry points in both engines to a
native Linux build of that source. This cross-target comparison assumes the same
defined integer behavior. The Windows x64 portability job runs the
[contract test](../tests/contract.rs) on a dedicated funclet fixture
and links its original LLVM module with Clang++ on Windows. It compares
100 native calls with both generated Rust modes.
