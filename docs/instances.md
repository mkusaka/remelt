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
