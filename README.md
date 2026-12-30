# Remelt

Melt LLVM IR. Forge Rust.

Remelt translates an integer and floating-point subset of LLVM assembly into a standalone Rust
library. The compiler, interpreter, runtime and emitted crate forbid unsafe
Rust. The emitted crate uses the standard library and needs no LLVM at runtime.
This is a [development build](docs/status.md). See the [input contract](docs/frontend.md)
before selecting a workload. It has no general C ABI or sandbox guarantee.
Version 0.2 adds [C callers](docs/c-abi.md), [guest library calls](docs/libc.md),
[persistent instances](docs/instances.md), computed jumps and a subset of
x86-64 Linux variadic calls. See the [migration notes](docs/compatibility.md).

For unmodified Clang output, start by checking the
[fixed numeric vectors](docs/vectors.md), [guest exception handling](docs/exceptions.md)
and [private-memory atomics](docs/atomics.md) supported by the translator.
The [C binding generator](docs/c-bindings.md) checks a caller's header
and explicit pointer extents against the LLVM signature. Its record
conventions target x86-64 Linux. The [translation validator](docs/translation-validation.md)
can additionally check individual integer functions against optimized Rust
using LLVM and Z3. Each check has a documented input domain.

## Try it

Use [Ohm](https://github.com/astral-experiments/ohm-rust) for local development.
Select the installed Ohm toolchain and check that both version strings show
Ohm. CI uses official Rust. On Linux install mold, Clang and LLVM including
llvm-as, llvm-link and llvm-dis. The following commands use Ohm's Cargo frontend.

```sh
rustc -V
cargo -V
export RUSTFLAGS="-C link-arg=-fuse-ld=mold"
cargo test --locked
cargo run --locked -- check examples/triangular.ll
cargo run --locked -- run examples/triangular.ll -- triangular 100
cargo run --locked -- emit examples/triangular.ll --opt -o triangular.rs
rustc --edition=2024 --crate-type=lib -O triangular.rs
```

The interpreter prints `5050`. Link the resulting library as an ordinary
Rust crate. For example, save the following in `demo.rs`.

```rust
fn main() {
    let result = triangular::run("triangular", &[100], 10_000);
    assert_eq!(result, Ok(5050));
}
```

```sh
rustc --edition=2024 -C link-arg=-fuse-ld=mold --extern triangular=libtriangular.rlib demo.rs
./demo
```

To start with C, try a translation unit containing only an unsigned integer function.

```sh
echo 'unsigned twice(unsigned x) { return x + x; }' > twice.c
clang -O1 -S -emit-llvm twice.c -o twice.ll
cargo run --locked -- run twice.ll -- twice 21
```

For a function that modifies caller data, verify the return value and
all resulting bytes before saving a new file. This example prints 65 and
creates a file containing ZBC.

```sh
printf 'ABC' > input.bin
cargo run --locked -- verify examples/byte.ll --opt --buffer input.bin --buffer-out result.bin -- exchange 90
```

Pass `--buffer-index 1` for a pointer after the first scalar argument.
The [C archive example](docs/compat-abi.md) exercises the original zlib
argument order. See [aggregate comparisons](docs/aggregate-c.md) for
field aliasing, in-place updates and rollback on exhaustion.

## Interface

Use `remelt verify INPUT --opt -- FUNCTION ARG` for one concrete differential check. This command runs rustc and executes the result. Use trusted inputs.

- `remelt check INPUT` parses and validates the supported subset.
- `remelt run INPUT [--fuel N] [--opt] -- FUNCTION [ARGS...]` evaluates unsigned
  decimal bit patterns. The default budget is one million fuel units, including memory charges.
- `remelt [emit] INPUT [--opt] [-o FILE]` writes a Rust crate root. Choose
  a fresh output path or omit it for stdout. The CLI refuses to overwrite files.
- A `.bc` extension selects the external llvm-dis adapter. Use a compatible
  LLVM version and trusted bitcode. A single text input needs no subprocess.
- Repeat `--link other.ll` to resolve symbols with llvm-link before parsing.
  Linked inputs share the input byte budget. Use trusted modules only.

## Design and evidence

- [Formal verification scope, results and replay](docs/formal-verification.md)

- [Candidate e85560d and signed artifact verification](docs/candidate-e85560d.md)
- [Source and branch coverage](docs/candidate-coverage.md)
- [Large-module compiler cost](docs/lz4-compile.md)

- [Whole-module scalar and vectorized LZ4](docs/lz4-roundtrip.md)
- [Clang optimization level matrix](docs/optimization-levels.md)
- [Upstream jsmn parser suite](docs/jsmn.md)
- [Lua VM shifts](docs/compat-vm.md)
- [Stack VM dispatch and recursive calls](docs/compat-stack-vm.md)
- [Stack VM translation and compiler profile](docs/stack-vm-performance.md)
- [Generated source reuse](docs/build-reuse.md)
- [External package consumer](docs/consumer-check.md)

- [CLI and standalone crate generation](docs/cli.md)
- [Upstream regression measurements](docs/final-regression.md)
- [Proof manifest](docs/proofs.json)
- [Clang and LLVM versions](docs/llvm-versions.md)
- [LLVM drift monitoring](docs/drift.md)
- [Translation and compilation cost](docs/performance.md)
- [Release gates and decisions](docs/roadmap.md)
- [Compatibility policy](docs/compatibility.md)
- [Frontend and compatibility limits](docs/frontend.md)
- [Fixed integer vectors](docs/vectors.md)
- [Aggregate values and overflow intrinsics](docs/aggregates.md)
- [Single-thread guest atomic instructions](docs/atomics.md)
- [Independent invocation tests](docs/loom.md)
- [Extended fuzz campaign](docs/fuzz-extension.md)
- [Bounded entry inlining](docs/entry-inlining.md)
- [Native and generated performance](docs/post-vector-performance.md)
- [Speculative shifts and optimization proof](docs/shift-proof.md)
- [Two-slot promotion verification](docs/promotion-proof.md)
- [LLVM 19 opcode inventory](docs/coverage.md)
- [Floating-point behavior](docs/floats.md)
- [Portability checks](docs/portability.md)
- [Reproducible build checks](docs/release.md)
- [Memory, lowering and a scalar benchmark](docs/backend.md)
- [Direct entry point assembly comparison](scripts/direct-cost.sh)
- [Checks and proof scope](docs/ci.md)
- [musl year conversion and DAG timing](docs/compat.md)
- [musl memcmp](docs/compat-extra.md)
- [LLVM compiler-rt parity](docs/compat-compiler-rt.md)
- [Guest heap and lifetime rules](docs/heap.md)
- [zlib and LZ4 compatibility](docs/library-gaps.md)
- [zlib compression and expansion](docs/zlib-roundtrip.md)
- [Extracted LZ4 sizing routines](docs/lz4.md)
- [musl decimal parsing](docs/atoi.md)
- [Security boundary](SECURITY.md)

The MIT license covers Remelt. Review the license of each input program
before distributing translated code.
