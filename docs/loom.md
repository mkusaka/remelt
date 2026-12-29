# Host concurrency and the scope of Loom

The interpreter borrows an immutable parsed module. A top-level buffer
call creates its own machine and installs fresh writable globals. The
generated library has the same ownership boundary. No lock, atomic
operation, scheduler or shared mutable machine coordinates these calls.
The CLI also uses a reader thread for subprocess output. That separate
I/O path is outside this experiment.

Loom explores interleavings of operations instrumented with its own
synchronization types. Adding a modeled barrier or shared handle around
these entry points would primarily test the harness. There are currently
no synchronization operations inside the runtime to instrument. Keep
Loom out of the production dependency graph. Revisit modeling if guest
atomics, a shared cache or concurrent reusable state introduce a real
synchronization protocol.

## Native-thread regression

Run `cargo test --locked --test isolation` using the selected Ohm frontend
locally or standard Cargo in CI. The [test](../tests/isolation.rs) runs
the same workload against a shared parsed module and a separately compiled
optimized Rust consumer. A barrier starts four scoped host threads. Each
thread visits all 256 byte inputs in a different order and uses a private
one-byte buffer.

The guest adds the input to a writable global initialized to 37. Both
the guest global and its staging buffer are written. A nine-unit budget
fails at copy-back and leaves the host byte unchanged. A subsequent
ten-unit call must start with the initial global and return and commit the
same wrapped sum. There are 2,048 invocations per engine.

This is a regression test under actual host scheduling. It does not
enumerate interleavings, establish absence of races, or support concurrent
guest execution.

The local Linux x86-64 run using Ohm 1.100.0-18 and mold passed all
4,096 invocations across both engines.
