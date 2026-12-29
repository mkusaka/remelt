# Translating C over every pair of byte arguments

Run `bash scripts/prove-c-pair.sh` with Clang, mold and Kani 0.69.0.
The `CLANG` and `KANI` environment variables can select different
executables. All inputs and generated binaries live in a temporary
directory. No LLVM text is filtered or rewritten.

The fixture accepts two unsigned bytes and stores their sum in an
unsigned byte. It then mutates that value by XOR with 90 if the first
input is smaller and 60 otherwise. The largest promoted sum is 510, so
the addition fits a C int. Conversion to an unsigned byte takes the low
eight bits. Neither branch can shift by an invalid amount or overflow a
signed type.

Two equivalent C spellings exercise different lowering decisions.

- An if/else updates the same local byte from separate control-flow
  blocks. The -O0 module must contain an actual conditional branch.
- A conditional expression selects the XOR mask. Its -O0 module must
  contain both a select and byte stack slots. The proof script requires
  the default Rust output to allocate a slot and the optimized output
  to eliminate the guest stack allocations.

Clang generates both forms at -O0 and -O2. For each of the four modules
a native executable enumerates 65,536 argument pairs in a fixed order.
All four raw tables must match. Rust checks the table size at compile
time and compares every position to a wrapping byte expression. For
each input module and both Remelt modes the interpreter and the compiled
public Rust entry must match that same table. This produces 1,048,576
execution comparisons at a budget of 128 fuel units.

Kani then imports the emitted modules directly. The
`pair_clang_translation` harness compares the promoted -O0 conditional
expression and both default -O2 variants against the same specification
for arbitrary independent u8 inputs. It uses the public named entry with
a fixed budget of 128 and an unwind limit of 12. Unwinding assertions
remain enabled. There is no symbolic assumption about the inputs.

This is a check of the concrete translations produced by the installed
toolchain. Native execution, compilation of the translated programs and
the parser run outside the model checker. The proof does not cover
arbitrary C source, the soundness of Clang, every budget or all possible
optimization passes.

With Clang 19.1.7, Ohm 1.100.0-18 and mold 2.37.1 on x86-64 Linux,
all 1,048,576 comparisons passed. Kani 0.69.0 reported zero failures
among 534 checks for `pair_clang_translation`, with 12 unreachable.

## Additional dispatcher experiment

A separate local experiment attempted to model-check the full -O0
if/else dispatch, including three unpromoted allocations and their
deallocation. Unwind 4 was insufficient for the name comparison in
memcmp. CBMC exhausted local memory at bounds 5 and 8. Neither experiment
is counted as a successful symbolic check. The checked-in script compares
this path exhaustively at fixed fuel under native execution and both
Remelt engines. Its Kani harness covers the three scalar translations
identified above.

Run `bash scripts/experiment-pair.sh` on a larger runner for the optional
unwind-5 check. It extracts the exact C source from the regular script,
builds the explicit branch at -O0 and requires three guest byte slots.
The script invokes Kani on the complete plain module with no replacement
runtime, stubs or disabled checks. It verifies the harness name and
success summary independently of the ordinary proof inventory.
