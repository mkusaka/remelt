# Integer intrinsic lowering

The decoder accepts scalar i1 through i64 forms of eight additional LLVM
intrinsics. The return width, overload suffix and integer argument types
must agree. Fast calling convention overrides and local definitions of
these reserved names are rejected at the call site.

| LLVM intrinsic | Value and lowering |
| --- | --- |
| `llvm.fshl` | Shift the concatenation of the first two arguments left and return its upper half. |
| `llvm.fshr` | Shift the same concatenation right and return its lower half. |
| `llvm.sadd.sat` | Add and clamp to the signed interval of the input width. |
| `llvm.ssub.sat` | Subtract and clamp to the signed interval of the input width. |
| `llvm.sshl.sat` | Shift left and clamp to the signed interval. |
| `llvm.ushl.sat` | Shift left and clamp to the unsigned interval. |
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

Saturating shifts use a left shift followed by an arithmetic (signed)
or logical (unsigned) right shift of the same distance. If this recovers
the input, keep the shifted value. Otherwise clamp according to the
original sign. The ordinary shift poison checks handle counts at least
as large as the width, independently for each supported fixed vector lane.

[The symbolic check](../proofs/saturating_shift.py) reads the shift
operators, predicates and signed endpoint adjustment from the lowering.
It requires the surrounding operand flow and the scalar and vector call
sites to match the modeled forms. A double-width shift followed by a
clamp supplies the reference for both signednesses at all 64 widths and
all valid counts. Eight negative controls substitute zero on overflow.
Six more change a shift, predicate or endpoint in the Rust source.
The model assumes ordinary bit-vector operations and comparisons.
Parsing, poison propagation and generated code are exercised separately by
[scalar and vector tests](../tests/vector_funnel.rs).

The signed add/subtract lowering computes the wrapped result and detects overflow from
operand and result sign changes. The first operand's sign selects the
appropriate endpoint. All temporary values count toward the normal
register, expansion and fuel budgets.

## Evidence

Run `bash scripts/prove-intrinsics.sh` with Z3 on PATH. The
[certificate generator](../proofs/intrinsics.rs) invokes the actual
frontend, including deferred shift guards, before and after optimization.
It first checks 432 partial two-lane comparison routes through masked
selection, 10,880 vector three-way comparison routes and 15,232 unary
routes. The partial comparison checks cover all integer predicates for
i32 and i64, all floating predicates for float and double, and pointer
equality and inequality. They check the operation and operands, then
consider both predicate outcomes for either live lane and
all extraction indices. They assume scalar predicate semantics.

The generator then emits 128 solver queries. The first 64 cover 16,128
[scalar three-way comparisons](#three-way-comparisons). The remaining
64 cover 13,152 lowerings, grouped by operand width. The generator
interprets the resulting operations as bit-vector terms and rejects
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

The second group includes 9,344 scalar integer lowerings and 2,720
signed vector saturation lowerings across both modes. For each integer lane
width and every lane of every supported vector length, the probe inserts
two arbitrary values into the selected lane of otherwise zero vectors,
then checks the extracted result against the widened signed clamp.
Constant-folded zero results use the original SSA destination to
distinguish comparison flags from full-width integer values.
A negative control changing the first XOR to OR in an isolated i8 query
produced a counterexample. These are translation checks for the lowered
instruction sequences. They assume the specified scalar operation
semantics and do not model rustc or the full runtime.

The other 1,088 lowerings in this group check vector fabs and copysign
on float and double. The expected result combines the magnitude bits of
the first operand with a zero sign or the sign bit of the second operand.
This covers signed zeros and NaN payloads without a floating conversion.

[Interpreter tests](../tests/intrinsics.rs) cover all signed byte pairs,
distinct funnel inputs at every width and invalid probability and overload
forms. [Native comparisons](../tests/computed_goto.rs) use Clang's rotate
and signed saturation builtins in a single C function at -O0, -O1, -O2,
-O3, -Os and -Oz. Each generated LLVM module runs unchanged under Clang,
the interpreter and both emitted Rust modes for 256 inputs.

The structural checks cover 7,616 unary selections in fully defined
vectors and 7,616 with alternating lanes missing. They also require the
parser to reject 3,808 constant extractions of missing lanes. Each
argument is a different SSA input. For each vector length from 1 to 16
and each extraction position, the result must depend on that input
through exactly the requested unary operation at the right width.
The check covers both emission modes for ctpop, ctlz, cttz, abs and
bitreverse at i1, i8, i16, i32 and i64, and bswap at i16, i32 and i64.
Optional poison flags are false here. These routing checks assume scalar
operation semantics. They are separate from the bit-vector solver totals.

[Integer unary entry checks](../proofs/unary.py) match the full Rust
body, including the fuel test and input and result masks. They cover
ctpop, ctlz, cttz and bitreverse for widths 1 through 64, plus bswap
for 16, 32, 48 and 64 bits. Each of the two modes provides 260 entries.
The checker rejects changes to a count direction, clamp and fuel test.

At widths 8, 16, 32 and 64 the emitter uses the corresponding unsigned
Rust type. For the other 60 widths it uses a masked u64. Z3 checks
the corrections after zero extension against operations on the original
width, including the subtraction precondition for leading zeros and the
zero-input case for trailing zeros. These checks assume the semantics
of Rust's integer methods. They do not cover LLVM's true poison flag.

On a slower machine, REMELT_INTRINSIC_TIMEOUT sets the Z3 wall-clock
limit in seconds for the batched intrinsic queries. The default is 240.
All 128 answers must be unsat.

## Three-way comparisons

Clang 20 can replace a C comparator such as `(a > b) - (a < b)`
with `llvm.scmp.i32.i32`. The scalar scmp and ucmp decoders accept a
result of 2 through 64 bits and operands of 1 through 64 bits. Signed
order uses the input width. A less-than result selects all ones at
the result width. Otherwise the normalized unequal bit gives 0 or 1.

The [intrinsic harness](../proofs/intrinsics.rs) checks the actual
register dependencies and widths before and after optimization.
For every width pair and both orderings, Z3 compares the selected
value to subtraction of the two opposite greater-than bits for all
operand pairs. These checks run independently of the funnel shift
assumptions. They establish only the scalar arithmetic.

For fixed vectors the result and both inputs must have the same number
of lanes (1 through 16). Input elements are i1, i8, i16, i32 or i64 and
results are i8, i16, i32 or i64. Both vector suffixes must match their
respective types. The same scalar lowering handles each concrete pair.
The route checks inspect the comparison operands, predicate, sign mask
and returned lane for all 10,880 combinations of widths, lane count,
lane index, ordering and optimization mode. These structural checks
complement the scalar solver checks. A separate Clang -O3 test compares
256 signed and unsigned records, including equal operands and signed
extremes, against native C and checks the entire buffer in both engines.
