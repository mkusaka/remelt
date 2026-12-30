# Finite traces and local rewrites

Run `verus proofs/translation.rs` from the repository root. Verus
`0.2026.12.27.fb52791` reported **12 verified, 0 errors** for
[the model](../proofs/translation.rs), including termination checks.

The premise-free `pipeline_witness` uses three different state encodings,
charges of two and three, and both terminal outcomes. Four fuel units
exhaust the budget, while five reach the selected return or trap.

## Charged dispatcher

The [interpreter](../src/interpreter.rs) and [general emitter](../src/codegen.rs)
charge the full length of a block before running its PHIs and instructions.
A model step starts at a charged entry and ends at the next charged entry,
return or trap. It includes any intervening uncharged call continuations.
States are abstract IDs. For example, an interpreter call stack and a vector
of emitted frames can have distinct IDs. Each event records a positive
charge and an abstract observation chosen by the simulation.

- `finite_trace` proves by induction on fuel that related starts have equal
  event sequences, remaining fuel and terminal outcomes. The premise is
  equal charges and observations at related states, with related successors,
  equal return values or equal trap IDs. The proof allows loops.
- `pipeline` composes two such simulations through an intermediate machine.
- `charge_boundary` proves that an unaffordable first step emits no event
  and preserves fuel. `threshold` proves a stronger statement for any run
  reaching a return or non-fuel trap. Its consumed fuel is the exact minimum
  for that outcome. Every smaller budget exhausts and every larger budget
  preserves the events and result with the exact surplus left over.
- `pc_group` proves a valid block index selects an existing 32-block group
  containing that index, including the partial last group. The inner match
  still needs the original function, block and continuation IDs.
- `local_dispatch` compares calling the outer dispatcher at every charged
  entry with reusing a helper whenever both the function and group match.
  For any current helper, the selected body receives the same full program
  counter and state. Applying `finite_trace` gives identical observations,
  remaining fuel and terminal outcomes. The model assumes each helper
  implements the same step, including any uncharged call continuations.
- `branch_dispatch` models bypassing an inner program-counter match.
  A self-edge repeats the same arm. Adjacent mutually branching blocks
  share one loop in the same 32-block helper. The entry match accepts
  either block with continuation zero. Entering the second arm skips the
  first one. Each arm keeps its charge, PHI reads, side effects and branch
  assignment. Only a matching target continues locally. A different
  target exits the loop for normal dispatch. The model assumes the branch
  preserves the function and resets the continuation to zero. It proves
  the selected block, group and trace agree for arbitrary fuel, including
  exhaustion between arms. The emitter excludes calls and unwind paths
  from this shortcut. The proof does not establish recognizer correctness.


## Optimizer

The local model follows [unsigned narrowing and folding](../src/opt.rs).
Given a sound upper bound strictly below the comparison constant, the
six unsigned or equality predicates reduce to their known bits. A
successful constant evaluation becomes a select with equal arms. Errors
remain in place. `local_sequence` proves by induction that the composed
rewrite preserves instruction count and the final value or first trap
for any sequence of these resolved expressions, including no-ops.

## Assumptions

The sequence model tracks one value with operands already resolved. It
assumes correct register substitution, bound inference and deterministic
constant evaluation. It does not establish the simulation premise for
the actual Rust code. The caller must relate initial states, prove local
steps and choose observations covering any relevant memory effects.
Steps must terminate between charges. Fuel affects only charge checks.
Extra charges such as guest allocation and buffer copies require a finer
step model or a separate proof. This result does not establish equal fuel
for private-slot elimination, verify code generation or cover host failures.

## Extracted unsigned comparison rules

[The optimizer extractor](../proofs/optimize.py) reads the comparison
guard and predicate table from `narrow_unsigned` and the six corresponding
comparison expressions from the runtime. It checks that the replacement
writes the original destination and selects the same bit on both arms.
Opcode strings become distinct enum tags. Other opcodes and the loop's
`continue` case mean no rewrite.

The extractor also checks the producer cases, the default bound,
the interpreter's argument
loads and instruction dispatch, and the relevant runtime expressions.

- `producer_bounds` proves that a masked argument is bounded by the
  mask. An AND with a constant is bounded by the masked constant in
  either operand order. A truncation or zero extension applies both
  masks, so its result is at most the mask for the smaller width.
  These inequalities hold even for arbitrary, noncontiguous masks.
- `initial_bounds` covers every untracked value, including forward
  references and loop-carried values. `install_bound` preserves a sound
  table after one justified update. The model fixes an arbitrary vector
  of possible values for the SSA definitions. No producer needs a
  previously inferred bound on an operand.
- `replacement` applies exactly to a recognized predicate with a bound
  strictly below the immediate. The selected bit lies in 0..=1 and
  agrees with the runtime predicate at every value up to the bound.
  `masked_operand` connects this result to the runtime's second masking
  of both inputs. The left operand can contain high bits. The immediate
  must already fit its comparison width.

The argument assumes well-formed SSA, matching operand widths and the
same mask function for the interpreter and optimizer. It checks the
local updates and decisions. It does not verify the Rust traversal or
establish equivalence of an entire optimized module.

## Constant evaluation and conditional branches

The [same extractor](../proofs/optimize.py) compares all five constant
evaluation cases in `fold` with the interpreter. For FMA, unary, binary,
comparison and cast instructions it checks the destination, the helper
name and each operand's position. The fields required to be immediate
must be precisely those read as values by the interpreter. For example,
a swapped cast width or reversed division operands break the check.

- `constant_result` treats the shared helper result as an arbitrary
  success or error. It checks the extracted select against an update
  of the original destination in an arbitrary register file. A failed
  evaluation keeps the instruction and its original trap.
- `constant_edge` compares the extracted conditional target with the
  replacement branch for every u64 condition and both successor labels.
  The interpreter's common branch path records the current block as
  predecessor in either case, preserving the edge used by PHIs.

The combined Verus unit for narrowing and folding verified 14 obligations
with zero errors. It assumes deterministic replay of the shared helper
with the same inputs. In particular this does not establish identical NaN
payloads across host implementations. It checks one instruction at a time
and assumes valid register indices. It does not verify the generated Rust.
