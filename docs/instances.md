# Stateful execution

Use a generated instance for a C module with private static state, or to
return a guest allocation to a second call. Keep each pointer token with
the instance that created it. Tokens have no cross-instance identity.
Never pass a host address. The interpreter takes the validated module in
its constructor and provides the same run method.

```rust
let mut guest = generated::Instance::new();
let handle = guest.run("make", &[], 1000)?;
let value = guest.run("consume", &[handle], 1000)?;
```

Each call replaces the fuel budget. The first call also pays for global
initialization. Successful returns release stack allocations and retain
writable globals, heap, allocation IDs and remaining live-memory limits.
Free guest allocations when done. The free functions run and run_with_buffer
still construct fresh machines. Pure modules need only a closed flag.

An error, including a bad name, wrong arity or exhausted budget, closes
the instance permanently. Dropping the machine on error avoids a full heap
snapshot and prevents reading writes from a failed call. Start a new
instance for independent work. Exclusive mutable access serializes calls.

The [Kani harness](../scripts/prove-instance.sh) checks the shared session
adapter on arbitrary budgets and first-call cost, a symbolic successful
value and a second trap. It checks one-time installation, refueling and
closure. Heap and global persistence are tested separately in
[generated code and the interpreter](../tests/generated.rs). The adapter
proof does not establish correctness of arbitrary executed instructions.

## Arbitrary call histories

The [Verus proof](../proofs/session.rs) models every finite call history.
Each action gives its own budget, execution cost on the incoming state and
a success flag. The model charges the initial data separately on the first
call. It proves that an instance is live exactly when every call so far
was successful and affordable. After any successful call the remainder
depends only on that call's budget, cost and initial charge. After any
failed prefix no suffix can reopen the instance. These claims assume the
execution costs and outcomes supplied to the model. They do not derive
them from a specific LLVM module.

C callers can opt into [checked scalar sessions](c-abi.md#stateful-checked-scalar-calls)
to retain one generated instance per host thread. The C token is distinct
from a guest address and remains releasable after a trap.

## Writable definitions with external linkage

For a closed set of guest modules, the caller can opt into an independent
copy of a named writable definition per instance. For example, compile a
client declaring `extern unsigned total;` and a separate definition
`unsigned total = 40;` to LLVM bitcode and run

```sh
remelt emit client.bc --link state.bc --guest-global total -o counter.rs
```

Give the LLVM symbol without its leading @. Repeat the flag for each
externally visible variable. The library equivalent is
`parser::parse_with_guest_globals(linked_ir, &["total"])`.
The frontend requires a definition with default or dso_local linkage
and a supported initializer. Missing, repeated, private, internal, weak,
thread-local and read-only selections fail. The default parser still
rejects these externally visible writable definitions.

Use this option only when all accesses to the selected object go through
that guest instance. Native callers cannot access the instance's copy as
a C data symbol. Initialization, pointer identity, lifetime and fuel
charges follow the internal writable global rules. Dropping the instance
discards its state.
