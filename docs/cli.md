# Command line

Run these examples from the repository root with `remelt` on PATH.
Place the command before the input and flags after it. Use `--help` for usage and `--version` for the package version.

```sh
remelt check examples/triangular.ll
remelt run examples/triangular.ll --opt --fuel 1000 -- triangular 10
remelt examples/triangular.ll -o triangular.rs
remelt emit examples/triangular.ll --emit crate -o generated
remelt emit examples/triangular.ll --emit c-abi -o generated-c
```

- `--guest-global NAME` places a named writable definition in [per-instance guest storage](instances.md). Repeat for additional symbols.
- `check` validates the supported IR subset and prints the function count.
- `run` interprets the input. After `--`, supply a function name and decimal
  unsigned argument bit patterns. The default function is `main` and the
  default budget is 1,000,000 fuel units. The second example prints `55`.
- `emit` is the default command. `--emit rust` writes library source to stdout
  or to a new file with `-o`. `--emit crate` requires `-o DIR`. Its parent
  must exist and the destination must be new, even if it would be empty.
  The generated directory contains `Cargo.toml` and `src/lib.rs`. The package
  uses Rust 2024, has no dependencies and disables publishing. A write error
  can leave a partial directory. Inspect it before retrying with a new name.

- `--emit c-abi -o DIR` creates a [Linux C ABI package](c-abi.md). Run
  `python3 generated-c/build.py` for checked scalar and buffer calls.
  Add `--sessions` for persistent checked scalar calls or `--native` for
  direct scalar calls that abort the host on traps. Both options can be
  combined. Choose a new directory before changing the build options.

Use `--zero-malloc` to select a [zero-filling allocator](heap.md)
for the entire module in run, verify and emit modes. This changes
the initialization contract. Omit it when testing for reads of
uninitialized malloc storage.

Use `--opt` to enable private slot promotion, unsigned narrowing and constant folding. To resolve
direct calls across files, repeat `--link MODULE` in input order, for example
`remelt check caller.ll --link callee.bc`. Linking invokes `llvm-link`. A single
`.bc` input uses `llvm-dis`. Use trusted LLVM tools and trusted inputs for
both operations. The combined input and resulting assembly are each limited
to 8 MiB, with at most 128 modules.

Verify a generated crate offline with
`cargo check --offline --manifest-path generated/Cargo.toml`. Local development
uses the Ohm frontend on PATH. A consumer can depend on the directory as a
path dependency named `remelt_generated` and call
`remelt_generated::run("triangular", &[10], 1000)`, which returns `Ok(55)`.
For small scalar functions, see [fixed-arity entries](backend.md#fixed-arity-rust-calls)
to avoid dynamic name lookup. The [external consumer test](../tests/entries.rs)
compiles emitted libraries and links an independent Rust executable.
See [the frontend contract](frontend.md) for input limits and semantics.

## Incremental output checks

```sh
remelt emit examples/triangular.ll --opt -o generated.rs
remelt emit examples/triangular.ll --opt --check-output generated.rs
```

Use the second command in a build or CI check with the same input, link
order and optimization flags. It regenerates Rust in memory and compares
the bytes in chunks. A match exits successfully with no output and leaves
the modification time unchanged, allowing a downstream build to skip
recompilation. Parsing and translation still run on every invocation.

A mismatch exits with status 1 and reports `generated Rust differs from output`.
Missing or unreadable files also fail with a diagnostic. The command never
creates or replaces the target. Use a regular file in a trusted directory.
The final path component cannot be a symbolic link. The option is exclusive
with `-o`, `--emit crate` and `--emit c-abi`. To check only the Rust source in a generated
crate, point it at `generated/src/lib.rs`.

## Concrete verification

```sh
remelt verify examples/triangular.ll --opt -- triangular 100
```

For this one invocation, the reference interpreter computes the expected
result before optimization. Remelt then evaluates the selected representation,
compiles its generated Rust with optimizations and unsafe code forbidden, and
checks the executable against that result. Success prints `5050`. Arguments
and fuel follow `run`. A reference trap fails the command before compilation.
Use trusted inputs and a trusted compiler. On Linux this command requires mold.
It does not invoke a native LLVM oracle or prove correctness for other inputs.

## Binary inputs and outputs

```sh
printf 'ABC' > input.bin
remelt verify examples/byte.ll --buffer input.bin --buffer-out output.bin --opt -- exchange 90
```

The call prints 65 and creates a new file containing ZBC. Both run and
verify accept a regular file up to 16 MiB as the first guest pointer.
Supply remaining integer arguments explicitly, including any length.
Globals and guest allocations share the memory budget with the buffer.
Fuel pays for both transfers. Omitting the output flag discards the final
bytes after checking them. The output file must be new, even if the input
and intended output are identical. Unix creation mode is 0600 before the
umask. A guest trap or verification failure creates no output. An I/O
error while writing can leave a partial new file.

Verification compares all bytes and the scalar return with the unoptimized
interpreter. It stages the two byte arrays as data files in a private
temporary directory and keeps paths and bytes out of the generated Rust.
Use trusted inputs and a private temporary filesystem. As with scalar
verification, the executable runs locally with the caller's privileges.

Use `--buffer-index N` with `--buffer` when the pointer is not the
first argument. Number the original argument positions starting at zero.
For a function declared as `unsigned f(unsigned seed, void *data, unsigned len)`,
use `remelt verify module.ll --buffer input.bin --buffer-index 1 -- f 7 3`.
Only the pointer is omitted from the argument list. The CLI keeps the
other arguments in order. An out-of-range position fails before executing
the guest, and no output file is created.
