# Integer intrinsic lowering

The decoder accepts scalar i1 through i64 forms of six additional LLVM
intrinsics. The return width, overload suffix and integer argument types
must agree. Fast calling convention overrides and local definitions of
these reserved names are rejected at the call site.

| LLVM intrinsic | Value and lowering |
| --- | --- |
| `llvm.fshl` | Shift the concatenation of the first two arguments left and return its upper half. |
| `llvm.fshr` | Shift the same concatenation right and return its lower half. |
| `llvm.sadd.sat` | Add and clamp to the signed interval of the input width. |
| `llvm.ssub.sat` | Subtract and clamp to the signed interval of the input width. |
| `llvm.expect` | Return the first operand. The second operand is a hint. |
| `llvm.expect.with.probability` | Return the first operand after checking a constant double probability in [0, 1]. |

The funnel count is reduced modulo the element width. Equal operands give
a rotation. A constant nonzero count needs two ordinary shifts and an OR.
A variable count uses a mask at power-of-two widths and unsigned remainder
elsewhere. For a reduced count n and width w, the secondary operand shifts
once by 1 and then by w - 1 - n. Even when n is zero, both counts are
legal and their combined effect erases the secondary operand. Width one
returns the selected half directly. This avoids oversized guest shifts
and requires no wider integer backend or native target instructions.

Signed saturation computes the wrapped result and detects overflow from
operand and result sign changes. The first operand's sign selects the
appropriate endpoint. All temporary values count toward the normal
register, expansion and fuel budgets.

## Evidence

Run `bash scripts/prove-intrinsics.sh` with Z3 on PATH. The
[certificate generator](../proofs/intrinsics.rs) invokes the actual
frontend, including deferred shift guards, before and after optimization.
It interprets the resulting operations as bit-vector terms and rejects
unrecognized instructions, mismatched widths, undefined registers and
unexpected control flow. For each width the solver seeks a wrong return,
a triggered guard or an oversized shift.

The independent funnel reference shifts a double-width concatenation.
The proof covers both directions for every constant count from zero
through the width and a symbolic count. For non-power-of-two widths the
model checks the actual remainder operands and substitutes an arbitrary
in-range residue for both sides. It relies on the ordinary unsigned
remainder semantics. For powers of two it compares the mask to the
unsigned remainder explicitly. The saturation reference uses an extra
signed bit and clamps before truncation. The hint cases compare against
the original input. The probability example uses 0.75.

The 64 solver queries cover 12,064 lowerings across both modes.
Of these, 2,720 check signed vector saturation. For each integer lane
width and every lane of every supported vector length, the probe inserts
two arbitrary values into the selected lane of otherwise zero vectors,
then checks the extracted result against the widened signed clamp.
Constant-folded zero results use the original SSA destination to
distinguish comparison flags from full-width integer values.
A negative control changing the first XOR to OR in an isolated i8 query
produced a counterexample. These are translation checks for the lowered
instruction sequences. They assume the specified scalar operation
semantics and do not model rustc or the full runtime.

[Interpreter tests](../tests/intrinsics.rs) cover all signed byte pairs,
distinct funnel inputs at every width and invalid probability and overload
forms. [Native comparisons](../tests/computed_goto.rs) use Clang's rotate
and signed saturation builtins in a single C function at -O0, -O1, -O2,
-O3, -Os and -Oz. Each generated LLVM module runs unchanged under Clang,
the interpreter and both emitted Rust modes for 256 inputs.
