# Translation validation for an input module

Run this on trusted local files with a compatible LLVM toolchain, rustc
and Z3. Build Remelt first with Ohm locally or Cargo in CI. The input
is an ordinary, unedited LLVM assembly module.

```sh
clang -O2 -S -emit-llvm probe.c -o probe.ll
python3 -B proofs/validate.py target/debug/remelt z3 probe.ll
python3 -B proofs/validate.py target/debug/remelt z3 probe.ll --function choose
python3 -B proofs/validate.py target/debug/remelt z3 loop.ll --max-blocks 20
```

A successful default invocation checks every definition, in source order,
in both default and optimized emission. Use the optional function selector
to check just one entry in the original module. Check the process exit code.
The script prints each result as it becomes available and may subsequently
fail on a different entry.

## Claim

For every vector of u64 input words for which the LLVM function has a
defined integer return, the optimized Rust consumer of its fixed entry
at maximum fuel returns the zero-extended LLVM bit pattern. The reference
uses each parameter's declared low bits. The consumer receives the entire
u64 vector. The checker requires at least one defined input for each entry.

1. Read one snapshot for both LLVM and Remelt. Assemble and disassemble
   the reference with LLVM. Run Remelt twice on the unmodified snapshot.
2. For each mode and selected function, check its generated name constant.
   Compile the generated Rust and a fixed-arity consumer with rustc at
   optimization level 3. Pass `u64::MAX` as fuel and encode a successful
   return as a zero-extended u128. Encode traps as 2^64 so no valid value
   can mask a trap. Reject a consumer with residual memory accesses,
   panic calls, unknown calls or any unrecognized instruction.
3. Independently parse the typed reference and consumer LLVM graphs. Build
   a bit-vector formula using edge predicates for branches and simultaneous
   PHI selection. Track poison through arithmetic, casts, comparisons and
   the selected arm of each select. Exclude immediate undefined behavior
   such as division by zero on an executed path. Require defined target
   behavior wherever the reference returns a defined value.
4. Ask Z3 for a defined input, then for one with an invalid or different
   target result. Require SAT followed by UNSAT. A timeout, unsupported
   form or unexpected answer fails validation.

## Loops and proof of coverage

By default the verifier processes acyclic graphs in topological order.
For cyclic graphs supply `--max-blocks N` with N from 1 through 256. This
counts all visited basic blocks, including entry and return. The verifier
tracks separate path environments and reads PHI operands simultaneously
from each predecessor snapshot. It requires an additional UNSAT answer
before the domain and equivalence checks. No live source path may pass
the bound. No target path for a defined source input may pass it either.
This proves coverage for that input module and limit. Increasing N can
help if the optimized consumer uses more blocks than the source.
Exploration above 2,048 block visits per graph fails without a result.

## Scope and trust

The accepted graphs are closed and use scalar integer arguments
and returns of widths 1 through 64. Supported operations include arithmetic,
bitwise logic, shifts, division, remainder, integer extensions and truncation,
comparisons, min/max, select, branches, integer switches and PHI nodes.
A switch compares the selector at its declared width and sends any unmatched
value to the default edge. Poison in the selector invalidates that path.
When multiple edges from one predecessor enter the same successor, the
validator combines their guards and requires consistent PHI operands.
It uses the same rules for acyclic and bounded control flow.

For `llvm.bswap` and `llvm.bitreverse` the validator concatenates slices
in reverse order.
It sums individual bits for `llvm.ctpop` and selects the nearest set bit
for `llvm.ctlz` and `llvm.cttz`. A constant flag controls poison on zero
for the zero counts and on the signed minimum for `llvm.abs`. The call
result must also satisfy any accepted integer `range` attribute whenever
its value is observed. The checker handles specific flags including
`nsw`, `nuw`, `exact`, `disjoint`, `nneg` and
`samesign`. Other LLVM forms can require new rules. Rust optimization can
also introduce unsupported forms. Rejection alone does not imply a wrong
translation.

The trusted base includes LLVM parsing and verification, Rust compilation,
the checker and Z3. The proof covers direct fixed entries for a concrete
module on the current host toolchain. It does not establish a theorem
about all modules, dynamic name dispatch, low-fuel behavior, native
calling conventions, memory effects or unwinding. Keep the independent
native differential tests and bounded fuel checks.

The no-file invocation used by CI checks a composed arithmetic function and
a branching function with a PHI, a counted loop, a switch with repeated
successors and a function combining all six unary intrinsics. It checks the
switch against a separate select expression in both directions and requires
a counterexample when one case constant changes. Two controls check that
changing either the leading-zero flag or the result range can invalidate
a translation at zero. The validator recompiles a deliberately changed
arithmetic emission and requires a counterexample for each mode. The controls also check
that a stricter target with latent poison is rejected and that poison in an
unselected arm does not invalidate the chosen value. An intentionally
insufficient loop bound must yield a live path even when comparing a
graph with itself.
