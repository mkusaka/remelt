# Translation validation over a full byte domain

Run `bash scripts/prove-byte.sh` with Clang, mold and Kani 0.69.0.
The optional `REMELT`, `CLANG` and `KANI` environment variables select
the executable paths. The script compiles the CLI with the locked
dependencies if `REMELT` is unset.

One fixed LLVM module defines a function of an arbitrary i8 input.
It takes different paths for negative and nonnegative signed bytes.
The negative branch uses an arithmetic shift and XOR. The other branch
uses multiplication and subtraction of a folded constant. A PHI joins
the two results before wrapping addition. There are no poison-producing
flags, and the constant shift count is in range.

The validation has three independent comparisons.

1. Clang builds the same unmodified IR at -O0 and -O2. A C driver writes
   all 256 results as raw bytes in ascending input order. The two files
   must be identical and exactly 256 bytes long.
2. The CLI parses and interprets that same IR with default translation
   and `--opt` for every byte, using the exact branch fuel threshold.
   All 512 evaluations must match the native table.
3. The CLI emits both Rust modules from the same file. Kani checks both
   public `run` functions unchanged. The symbolic input and budget each
   range over all u64 values. A separate wrapping Rust expression must
   match the native byte at the low-eight-bit index. The two public
   functions must return exactly that byte for sufficient fuel and an
   error for smaller budgets. This includes the entry mask, named
   dispatch, signed comparison, arithmetic, predecessor choice and result
   mask. The generated files must differ so this example also exercises
   the optimization pass.

The negative path costs 2 + 3 + 3 instructions and the nonnegative path
costs 2 + 4 + 3. The last block includes the PHI and return. The harness
uses an unwind bound of 12 with unwinding assertions enabled. The guest
graph is acyclic. The error test checks the absence of a successful result,
without constraining the text of the error.

This is a per-module translation check. The frontend runs concretely before
symbolic verification. The result does not quantify over arbitrary input
programs or establish that the compiler is correct for every possible IR.
Clang, the C driver, host tools, Rust tooling and Kani remain in the trusted
validation environment. No host pointers are passed across the guest API.

In the local Kani 0.69.0 run the harness reported zero failures among
496 checks, with five unreachable checks. As a negative control, replacing
the XOR operand 85 with 86 only in a temporary copy of the plain generated
module failed exactly the assertion comparing its public result to the
expected value. The oracle and optimized module were unchanged.
