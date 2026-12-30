# SSA and control-flow proof boundary

Run `verus proofs/ssa.rs` from the repository root. Verus
`0.2026.12.27.fb52791` reported **19 verified, 0 errors** for
[the model](../proofs/ssa.rs), including termination obligations. These are
proofs over mathematical sequences, register files and normalized payloads.
The production Rust code is outside the Verus translation unit.

## Edge substitution

[The interpreter](../src/interpreter.rs) reads all leading PHIs using the
previous block, stages destination/value pairs, then drains the pairs into
the register file. In `staged_suffix`,
induction over the remaining queue keeps the pre-edge file fixed while
allowing any partial register state. This proves `parallel_phi` for every
register. A destination receives its right-hand side evaluated before any
writes. An unrelated register retains its value. This includes cyclic copies
and shadow PHIs. A right-hand side is a pure function of destination and
old file after predecessor selection. Valid register indices, one definition
per destination and a matching incoming edge are premises.

[The general emitter](../src/codegen.rs) uses tuple assignment for groups
of up to 16 PHIs with identical ordered predecessor lists. Other groups
use the staged queue. `tuple_phi` proves that for any nonempty group
with that shared order, selecting the first matching slot once and
evaluating a tuple of operands from the old register file agrees with
matching each PHI separately. Missing predecessors give the same trap
before any write. The proof models Rust destructuring assignment as
evaluating all operands before assigning destinations in order. It assumes
that the emitted arms preserve the operand at each slot.

[Switch lowering](../src/parser.rs) emits a sequence of equality tests.
`switch_destination` proves by induction that the chain reaches the table
target on a hit and the default otherwise, including an empty case list.
Keys and selector are assumed normalized to the same integer width, with
distinct keys and fresh intermediate blocks. The statement concerns the
destination, independent of fuel or step counts.

For `rewritten_phi`, map each new predecessor back to its original switch.
If each new arm supplies the original value for that edge, staged execution
implements the original simultaneous assignment. The parser checks equal
operands for repeated predecessors and remaps occurrences using its
`owners` lists. Correct construction of those lists and preservation of all
arms during sorting and deduplication are assumptions. This does not verify
the dominator algorithm or the parser's validation checks.

## Poison shadows

[Poison lowering](../src/poison.rs) represents a value by a payload and a
Boolean shadow. The abstraction forgets the payload when poisoned.

- `select_refines` proves a poisoned condition poisons the result, while
  a defined i1 condition propagates only the chosen arm's poison.
- `total_binary` proves shadow OR implements strict propagation for any
  total payload operation. Partial operations require separate guards.
- `freeze_refines` proves that choosing zero for poison always yields a
  defined result, preserves defined inputs and is idempotent.
- `guarded_count` proves the sanitized shift count is below the width for
  widths 1 through 64. It preserves a valid count with defined operands
  and characterizes precisely when the result shadow is clear.

[The shift flag check](../proofs/shift_flags.py) extracts the constant
count test, dynamic comparison, inherited flags, combining operation
and fallback count from the poison lowering. It compares the temporary
chain to the `guarded_count` condition over canonical counts at each width.
It considers each operand with and without a shadow register. A present
shadow can be clear or set. Eight Rust mutations must give counterexamples.

These local results assume correct shadow allocation and initialization,
propagation to all affected instructions, canonical i1 values, and correct
payload operations. They do not establish worklist completeness, guard
placement at observable uses, or all LLVM sources of poison.

## Poison flag discovery

Run `verus proofs/worklist.rs`. The [worklist proof](../proofs/worklist.rs)
models the first phase of [poison lowering](../src/poison.rs). Its six
verified functions include a one-node cycle that enqueues itself once.
No graph-size bound is used.

Let the seeds be the original queue and the edges be the recorded
dependencies. For any successor-closed superset C of the seeds, the
following invariant holds initially and after every pop.

- Discovered nodes, flagged or pending, include all seeds and lie in C.
- Every successor of a flagged node has been discovered.

The rest of the queue may still contain the popped node. The invariant
therefore handles repeated edges, cycles and duplicated seeds. At queue
exhaustion the flagged set is closed and lies in every such C, making it
the least successor-closed superset of the seeds. Each first visit adds one
flag. The pair consisting of the unflagged vertex count and pending item
count decreases lexicographically, even with duplicate work items.

This argument assumes a finite graph with valid register IDs. It models
queue membership as a set and uses the actual item count separately.
Implementations must push exactly the recorded successors on first visit
and none on revisits. The proof does not check the completeness of edge
construction, subsequent instruction rewriting, host allocation or the
final register limit.


## Dynamic lanes and total operations

The shadow model proves preservation for every total unary operation.
It treats the output bits as a function of the operand bits and copies
the input flag. The ternary lemma models the two successive flag
disjunctions for a fused multiply-add. If every input is concrete, the
payload function determines the result. Otherwise the output is poison,
even when a zero multiplier would make one input numerically irrelevant.
These arguments require a total payload function. They do not establish
IEEE arithmetic correctness or apply to operations that can trap.

For dynamic extraction, induction on the prefix length shows that the
select chain chooses exactly the indexed cell or poison if the index is
outside the prefix or poisoned. For insertion, the inner select replaces
one lane and the outer validity test poisons all lanes for an invalid
index. The proof covers arbitrary other poisoned lanes. The implementation
uses zero-extended unsigned indices and a maximum of sixteen lanes.
The [lane tests](../tests/vectors.rs) separately exercise the generated
scalar instruction sequence and its optimization.

## Partial vector operations

The masked conversion lemma models the two selects and freeze in
[the lane lowering](../src/vector.rs). For an arbitrary acceptance
predicate admitting zero, the scalar conversion receives a concrete,
accepted argument. An invalid or poisoned source still gives a poisoned
result. The [range proof](../proofs/conversions.py) separately checks
the floating-point predicate. This lemma assumes the implementation
returns the specified payload for every accepted argument.

For the true-flag forms of ctlz, cttz and abs, the exceptional unary
lemma proves that a poisoned input or a match with the exceptional
bit pattern makes the lane poison. Otherwise it preserves the unary
result. The payload operation is total, including on the exceptional
input. The proof is independent of the other lanes.

## Block-local registers

For large split dispatchers, [the emitter](../src/block_locals.rs)
classifies each virtual register by a scan of the function. A read
precedes the destination write of its own instruction. Arguments are
shared from the start. A read before definition, a second definition
or a read from another block makes the register permanently shared.
Only scalar, freeze, load and GEP definitions in blocks without PHIs,
calls, landing pads or unwind transfers qualify for a Rust binding.

The `block_lifetime` lemma proves that every accepted slot begins with
one eligible definition and all subsequent accesses are reads in that
same block. The `split_register_write` lemma shows that updating the
selected storage preserves the logical register file and that writing a
local leaves the frame unchanged. These are models. They assume complete
enumeration of the instruction operands, correct eligibility decisions
and the same expression values on both paths. The [dispatch regression
test](../tests/generated.rs) compares generated code with interpretation
across fuel limits, including a trapping division and a live-out value.
