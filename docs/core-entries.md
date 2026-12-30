# Core-only direct entries

`remelt::codegen::generate_core(&module, name)` emits one fixed-arity
`#![no_std]` Rust library from a validated, global-free module. The entry
is numbered zero regardless of its position in the original module.
A pure function exposes `entry_0`. A read-only function exposes `buffer_0`
and `buffer_at_0::<POS>` with one borrowed byte slice. Transfer charges,
guest address checks, fuel and guest traps use the same direct lowering
as the standard generator. The caller receives `Result<u64, &'static str>`.

The selected body must fit the direct backend's control-flow and register
bounds. Calls, stores, allocations, FMA, casts other than integer extensions
and truncation, and unary operations outside the directly lowered set
are rejected. Other functions may remain in the input but cannot be
called. This API has no general interpreter fallback, foreign exports,
allocator or panic handler. A final application supplies its normal
link environment. Arbitrary entries may still require compiler support
routines or panic machinery.

Build the example with Cargo and pass a textual IR file and an entry name.
It runs the usual promotion, narrowing and constant folding passes first.

```sh
cargo build --locked --bin remelt --example emit_core
target/debug/examples/emit_core kernel.ll reduce > kernel.rs
rustc --edition=2024 -O --crate-type=rlib kernel.rs
```

## Comparing complete executables

On little-endian Linux with Clang, mold, GNU nm, objcopy and Python 3, run

```sh
python3 scripts/bench-core.py target/debug/examples/emit_core target/debug/remelt
```

The integer workload applies a dependent shift, xor, multiply and add
16 million times. The reduction sums a variable-length prefix of 16,384
words 4,096 times. Each run starts from a different command-line seed.
All three executables must return the same checksum for each seed.
The reduction owns its 64 KiB array on the stack in both languages.

* Native C compiles the kernel and its loop together at `-O3`.
* The core-only variant translates Clang `-O1` IR and compiles the generated
  Rust and its loop together at `-O` with `panic=abort`. Native and core-only
  variants link the same C main object. Both wrappers have the C signature
  `uint64_t kernel_probe(uint32_t)`. The Rust wrapper explicitly uses
  `extern "C"`. Only this wrapper's unique object symbol is renamed.
  No pointers cross the boundary. The two kernels link without the Rust
  standard library. The script fails if additional unresolved symbols remain.
* The standalone variant uses ordinary `remelt emit --opt` and `rustc -O`,
  including its own Rust main, argument parsing, output and standard library.

All executables use mold and stripped symbols. The script rotates execution
order across 18 rounds. A small C launcher measures child process CPU time
and peak RSS with Linux `wait4`, avoiding a large Python parent's resident
footprint. Figures include process startup. File sizes exclude shared
libraries. These tiny processes are sensitive to RSS accounting granularity.

One Linux x86-64 run used Clang 19.1.7 and Ohm 1.100.0-18, with CPU affinity
restricted to one logical processor on a shared host.

| Workload | Executable | CPU ms min / median / max | Peak KiB | File bytes |
| --- | --- | ---: | ---: | ---: |
| Integer | Native C | 29.969 / 39.812 / 114.711 | 512 | 5,080 |
| Integer | C main + core Rust | 31.583 / 49.307 / 118.528 | 512 | 5,120 |
| Integer | Standalone Rust | 32.511 / 42.928 / 81.794 | 1,072 | 337,008 |
| Reduction | Native C | 4.272 / 7.940 / 29.680 | 640 | 5,408 |
| Reduction | C main + core Rust | 4.104 / 6.868 / 64.942 | 640 | 5,688 |
| Reduction | Standalone Rust | 4.419 / 9.038 / 42.121 | 1,084 | 337,392 |

The core-linked images grew by 40 and 280 bytes over C. Both standalone
images exceeded the proposed 2× size bound. The core integer median was
1.24× native, above the proposed 1.2× arithmetic target. The wide CPU
ranges limit timing conclusions. These measurements cover two specific
workloads and do not establish general performance targets.
