# Complete stack VM dispatch loop

[The stack VM experiment](../scripts/compat-stack-vm.sh) runs bytecode through
Terence Parr's [simple-virtual-machine-C](https://github.com/parrt/simple-virtual-machine-C/tree/6d871bd299a31f83ddc1150e8941e9b03405c817).
The script pins the commit and SHA-256 digests of `src/vm.c` and `src/vm.h`.
The BSD-licensed upstream files and generated binaries stay in a temporary
directory. No interpreter implementation or upstream example program is
copied into this repository.

On Linux, use matching Clang, llvm-link, opt and llvm-as tools, mold, Rust
and the Ohm Cargo frontend locally. The first command downloads pinned
sources. The alternative uses an existing checkout of that revision.

```sh
bash scripts/compat-stack-vm.sh
STACK_VM_SRC=/path/to/simple-virtual-machine-C/src bash scripts/compat-stack-vm.sh
```

## What crosses the translation boundary

The native reference compiles the original VM with Clang -O2 and a small
bridge that supplies bytecode, two global slots and an entry address of
zero. It first checks every answer against an independent arithmetic
formula. The reference exports the input, result and bytecode words for
each case. The generated Rust receives the same program through a byte
buffer at runtime. The program is not a compile-time constant.

For the translated version, Clang compiles the original VM, bridge and
a separate silent host at -O1 with vectorization and builtin substitution
disabled. Preprocessor definitions rename three host service symbols.
The replacement print services discard output and the stop service cannot
return. The valid test programs use none of them. llvm-link combines the
three units. LLVM opt internalizes everything except the bridge and runs
its O1 pipeline. This eliminates unused host services and inlines the
interpreter into the bridge. The script verifies the module with llvm-as
and requires the integer dispatch switch to survive. Remelt then translates
the resulting LLVM assembly without textual edits.

This tests the entire fetch/decode/execute loop with the upstream operand
stack and call contexts. The first attempt failed on an array of 100
named context structs inside the VM struct. Supporting that layout let
the guest index local variables through a dynamic call depth. Calls and
returns here are bytecode operations implemented by the upstream VM.

## Results

A local Linux x86-64 run used LLVM 19.1.7, Ohm 1.100.0-18 and mold. The
Rust executable was built with optimization and unsafe code forbidden.
Each of the two emissions passed all five programs.

| Program | Input interval | Executions per emission |
| --- | --- | ---: |
| Arithmetic 5n + 11 | −128 through 128 | 257 |
| Square using call, local store and return | −128 through 128 | 257 |
| Pop and equality against 7 | −128 through 128 | 257 |
| Triangular sum by branching and global updates | 0 through 128 | 129 |
| Recursive factorial | 0 through 12 | 13 |

All 1,826 translated executions matched native C and left the bytecode
buffer unchanged. Each used a budget of two million units. This comparison
covers defined programs and bounded signed arithmetic. It excludes tracing,
printed output, erroneous bytecode, VM creation and teardown, and the
upstream test executable. Never supply untrusted programs to this native
reference. The [Lua experiment](compat-vm.md) separately tests one VM
operation across multiple optimization levels.
