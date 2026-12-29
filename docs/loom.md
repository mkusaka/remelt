# Host concurrency and the scope of Loom

The interpreter borrows an immutable parsed module. A top-level buffer
call creates its own machine and installs fresh writable globals. The
generated library has the same ownership boundary. No lock, atomic
operation, scheduler or shared mutable machine coordinates these calls.
The CLI also uses a reader thread for subprocess output. That separate
I/O path is outside this experiment.

## C buffer and session handles

The optional [C adapter](c-abi.md) has one shared operation.
A process-wide relaxed atomic issues nonzero handles to thread-local
slots. The counter provides uniqueness. It does not publish memory
between threads. A checked increment makes the maximum counter value a
permanent exhaustion sentinel. A failed host allocation can consume an
ID without making it available again.

Run the isolated verification crate with the selected Ohm frontend
locally or Cargo in CI.

```sh
cargo test --locked --manifest-path verification/loom/Cargo.toml
```

The [Loom tests](../verification/loom/src/lib.rs) compile the exact
[staging implementation](../src/driver/abi_buffer.rs) with Loom's atomic
counter and thread-local storage. A tracked wrapper around each ordinary
vector lets Loom detect leaked staging storage when an execution ends.
An earlier attempt to count drops immediately after joining a worker
failed because the modeled join notification can precede TLS destruction.
Checking at execution end covers both explicit release and thread exit.

Two workers contend for the first two IDs in one model and for the last
available ID in another. The tests check that competing calls never get
the same live ID, a released handle fails, a later allocation rejects
prior IDs, and exhaustion cannot wrap the counter back to zero. The
third model exercises a session racing with a buffer and another session.
It substitutes a tracked private counter for the guest, includes the
actual session adapter, and checks independent updates, invalid IDs,
explicit release, thread exit and stale IDs after reopening. The
tests bound thread and operation counts. They do not prove fairness,
resource availability, pthread internals or shared guest execution.
Loom is a verification-only dependency.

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
