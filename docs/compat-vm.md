# Lua 5.4.7 integer shift operation

[The VM comparison script](../scripts/compat-vm.sh) uses the public
[Lua 5.4.7 source archive](https://www.lua.org/ftp/lua-5.4.7.tar.gz).
It checks the SHA-256 digest before extraction and builds in a disposable
directory. No Lua source or bytecode is vendored.

```sh
bash scripts/compat-vm.sh
LUA_ARCHIVE=/path/to/lua-5.4.7.tar.gz bash scripts/compat-vm.sh
```

Use Linux with mold, rustc, the Ohm Cargo frontend locally, tar and
sha256sum. The download also needs curl. Set `CLANG`, `LLVM_EXTRACT` and
`LLVM_AS` for versioned tools from one LLVM installation. The offline
invocation uses the same archive digest.

Lua's bytecode interpreter calls `luaV_shiftl` for integer shift operations,
including `OP_SHL`. A negative count shifts right with zero fill. Counts
at least as large in magnitude as the integer width yield zero. The script
compiles unmodified `lvm.c` twice in different ways.

- The native oracle links a separate driver to the Clang -O2 object with
  section garbage collection. Unused interpreter dependencies fall away.
- Each of six Clang optimization levels produces LLVM assembly for the
  translation unit. llvm-extract isolates the original function and llvm-as
  verifies its IR. Remelt emits both default and optimized Rust. A safe Rust
  driver compares every return bit pattern with the native oracle.

The corpus has 256 operand samples, including zero, minus one and signed
extrema. Each is paired with every count from -80 through 80 and both signed
64-bit extremes. Each configuration therefore checks 41,728 calls. The
experiment covers one real VM operation. It does not validate the dispatch
loop, Lua object representation, garbage collector or complete programs.

## Observed translation gap

Clang 19.1.7 at -Oz speculated a variable left shift before a `select`
that chose zero for counts above 63. For operand 1 and count 65, eager
shift validation initially trapped although LLVM's unselected poison
value does not affect the result. The native result was zero. Keeping
out-of-range counts in the comparison exercises this distinction.

After adding variable-shift poison handling, the offline run on x86-64
Linux with LLVM 19.1.7, Ohm 1.100.0-18 and mold passed all 500,736
comparisons. Each of -O0, -O1, -O2, -O3, -Os and -Oz passed both with
and without Remelt's `--opt`. The check includes the failing count 65.
