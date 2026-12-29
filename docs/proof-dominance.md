# Dominance at a stable iteration

Run `verus proofs/dominance.rs` from the repository root. Verus
`0.2026.12.27.fb52791` reported **17 verified, 0 errors** for
[the model](../proofs/dominance.rs), including termination checks.

The premise-free `loop_witness` constructs a three-node graph with a
back edge. It verifies the index and fixed-point premises, instantiates
soundness on a path through the loop and checks a negative query.

## Statement

For any finite number of blocks, assume a stable parent table and a
well-formed DFS index as specified below. If the interval check in
[Dominance::dominates](../src/dominance.rs) accepts block D as dominating
block B, **every finite CFG path from entry to B contains D**. This is
the soundness direction needed by the cross-block definition check in
[the parser](../src/parser.rs). Paths can revisit blocks. Neither the
block count nor the path length has a fixed verification bound.

## Correspondence and proof

Rename each node by its reverse-postorder rank, with entry at zero.
`covers` is the Rust half-open interval comparison. `indexed` requires
strictly decreasing parent ranks, unique entry clocks starting at zero,
nonempty intervals, parent containment and nested overlapping intervals.
It also requires that any subtree entered strictly between a parent and
one of its children has finished by that child's entry. Under these local
clock conditions, `climb` and `interval` show that the interval test is
equivalent to membership on the parent chain.

The inner loop in `Dominance::compute` replaces the higher-ranked endpoint
by its parent. `common` and `nearest` prove by induction on the sum of ranks
that this terminates at the nearest common ancestor. `all_preds` folds that
operation over a nonempty predecessor list and proves that the result
covers every predecessor, including repeated edges.

`fixed` models a full iteration with no changes and all parents known.
For each non-entry block, its parent equals the result of folding all
valid predecessors. Thus `edge` shows that every strict ancestor of a
block also covers each predecessor. Finally `sound` follows an arbitrary
path backwards, shortening it by one edge until D is encountered. At
entry only the root can cover the root.

## Conditional convergence

A completed sweep visits each non-entry slot once. Model the parent table
as a vector of ranks, using the block count as the unknown sentinel.
Assume each sweep preserves a chosen invariant and no component increases
in rank. Under these premises, `progress` proves that any changed table
strictly decreases the sum of ranks. `convergence` proves that iterating
the sweep for at least the initial sum reaches an invariant fixed point.
For n slots initially bounded by n, at most n² changing sweeps are possible,
followed by one unchanged sweep to detect termination. This is a bound on
iterations, independent of the number of incoming edges per block.

The convergence result assumes a total deterministic sweep, including
successful predecessor initialization and terminating inner intersections.
The nonincrease premise must hold for every reachable sweep. A stable
sweep gives the `fixed` equations above when all parents are known and each
slot is updated once by the modeled predecessor fold.

## Boundary

This conditional proof assumes the CFG predecessor lists describe all
actual edges, entry has no predecessors, the rank mapping is a bijection,
and the Rust traversal and iteration produced the stated index and fixed
point. It does not derive rank monotonicity from the Rust
loop, prove construction of the DFS clocks, or establish completeness
of the dominance test. Same-block
instruction order and choosing the predecessor as the use site for PHI
operands are separate parser obligations. The exhaustive four-node graph
test in the implementation checks the concrete algorithm independently.

## Parser checks on concrete SSA uses

[The extractor](../proofs/parser.py) verifies the dominance query and
the parser branch that decides each register use. It extracts the type
enum with structural equality, the use record, the definition vector
and the two clock vectors. The projected decoder retains the argument
count, drops unrelated fields and replaces error formatting with static
diagnostics. Continuing the validation loop is success for that use.

For every valid register index and in-range block indices with equal
clock-vector lengths, success requires a present definition and matching
type. Given those two conditions, arguments are accepted. A nonargument
must have a strictly earlier definition in the same block or a definition
whose interval includes the use block's entry clock. No ordering or
nesting of the clocks is required for this equivalence. Interpreting the
intervals as path dominance still needs the graph hypotheses above.

The same unit verifies temporary register allocation. Below 16,384
entries it returns the old length and appends one undefined slot,
preserving the prefix. At or above that bound it returns an error and
leaves all slots unchanged. Neither result changes the argument data.

The pinned Verus run reported 6 verified, 0 errors. This checks the
per-use decision and temporary allocation. It does not prove collection
of all uses, construction of valid indices or correctness of the entire
parser.
