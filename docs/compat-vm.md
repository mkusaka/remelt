# Lua 5.4.7 VM operations and bytecode finalization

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

## Values, source locations and bytecode

The [value and bytecode driver](../scripts/compat-lua-values.sh) uses
the same archive digest. It links unmodified lvm.c, lobject.c, lctype.c and
lcode.c with a small C client. LLVM internalization and global dead code
elimination keep the functions reachable from the client. Use matching
Clang, llvm-link and opt from LLVM 19 on x86-64 Linux.

```sh
for mode in --interpret --whole --opt; do
    bash scripts/compat-lua-values.sh "$mode"
done
```

Each comparison checks the result and all 192 buffer bytes, including
untouched canaries. The first 1,417 samples cover integer conversion of
double and tagged values in all three rounding modes, signed floating
remainder with Lua's correction, UTF-8 escapes, hexadecimal digit values,
ceiling log base two and source descriptions. The native executable and
the translated code use the same Lua source files and host data layout.

Another 288 cases run Lua's final compiler pass on synthetic instruction
arrays with up to 40 entries. They combine forward chains or cycles of
jumps, four return and tail call forms, varargs and pending closes.
The client implements the syntax error callback as a trap. The jump
distances fit the instruction format by construction. No valid case
should call the callback. The test compares every rewritten instruction,
and does not execute the arrays as programs or load arbitrary chunks.

## Binary chunk writer

Run `bash scripts/compat-lua-dump.sh --all` to compile the entire
upstream ldump.c translation unit with a checked in-memory writer.
The callback returns a nonzero status before any write beyond its
specified capacity. The driver records the exact status, length and
all 256 bytes, including the prefix retained on errors and the untouched
suffix. Inputs include integers, floats, nil, booleans, optional child
functions, line information and stripped debug sections.

The native Lua loader and VM execute each complete native chunk and
check its integer return. Of 256 cases, 156 loaded and executed and
100 reached the writer's capacity limit. Both interpreter configurations
matched all 256 native records on x86-64 Linux with Clang 19. The loader
only receives locally constructed native output.
