# Counted scalar loops

[The scalar backend](../src/dag.rs) visits blocks in reverse postorder.
A normal backward edge restarts its scan. [Counted loops](../src/counted.rs)
replace eligible self-edges with a Rust range and one fuel test. They can
use the existing small-body inlining policy if no other backward edge
remains. A function with an unrecognized cycle retains the outer dispatch
loop.

## Eligibility

The block must have at most 64 lowered instructions, including a PHI
whose backedge input adds or subtracts a power of two from that same PHI.
The step may also use a negated literal. The comparison immediately before
the terminator must exit on equality of the counter and an invariant
value. Either operand order and either observation point (before or
after the step) work. The comparison may be expressed as a non-equality
test on the backedge.

Precharging the whole block would reorder failures in a trapping loop.
The recognizer therefore permits only total operations, including
modular integer arithmetic, valid constant shifts, scalar integer
comparisons and casts, selects, PHIs and no-ops. It rejects any bound
assigned inside the block. It only runs in the existing register-only
backend on validated inputs without module globals.

## Counting, fuel and PHIs

For a unit step and width w, let m = 2^w, x be the entry PHI, and z the fixed limit.
The number of taken backedges is the least nonnegative residue modulo m
of z - x for increments, or x - z for decrements. Subtract one before
taking the residue if the branch compares the stepped value. Both
subtractions use wrapping u64 operations and the final width mask.

For a step of 2^k, the low k bits remain unchanged through wraparound.
If these differ between the initial value and the bound, equality is
impossible. The loop consumes all affordable visits and traps, leaving
fuel modulo C. Otherwise shift both operands right by k and apply the
unit-step formula at width w-k. A pre-increment or post-increment
observation still differs by exactly one step in this smaller ring.

If B is the number of taken backedges and C the positive block cost,
the loop needs B + 1 visits. This can be 2^64. Before forming that sum
the generated code checks B < fuel / C. Success proves both the sum
and its product with C fit u64. Failure immediately reports fuel
exhaustion and leaves fuel modulo C, as repeated charges would do.
No writes or traps can precede that failure within the block.

On each taken backedge the backend stages all PHI values before writing
any destinations. The last visit is emitted separately without a PHI
update, so the exit edge reads the original last-iteration registers.
This duplicates the block's computation once. The 64-instruction cutoff
bounds source growth.

## Verification

Run `verus proofs/counted.rs` with the pinned verifier. The [model](../proofs/counted.rs)
verified 14 obligations with zero errors. It proves the first equality
visit for every modulus greater than one, both step directions and both
observation points, as well as the fuel guard, arithmetic bounds and
failure residue. The scaled model also proves preservation of the low
residue and equivalence to the quotient counter. It uses mathematical indices, normalized endpoints,
a constant limit and a positive constant cost. The separate [machine arithmetic check](../proofs/count_words.rs)
verified eight obligations. It checks the Rust mask expression for
widths one through 64, wrapping subtraction followed by masking,
the low-bit equality test and right shifts of both endpoints. It
relates these operations to residues and quotients in the integer
model. Run `verus proofs/count_words.rs` to repeat it. The source
expressions are modeled explicitly, so a change to the emitter or
runtime requires reviewing correspondence again. The recognizer
and preservation of arbitrary block bodies remain outside these proofs.

Run `cargo test --locked --test counted_loops` with the local Ohm
frontend or CI Cargo. [The tests](../tests/counted_loops.rs) check
28,160 combinations of step encoding, observation point, i3 endpoints
and fuel with simultaneous PHI swaps. They also check 92,160 strided
i4 cases, including mismatched low bits, pre/post observations, positive
and negative encodings and the half-modulus step. They cover a 2^64-visit
rejection, a changing bound, a possible division trap and an unmodified
Clang reduction against native execution, interpretation and both
emissions.

## Performance experiment

Run `bash scripts/bench-counted.sh`. Set `BASELINE_REMELT` to a previously
built CLI for the third comparison. The local baseline produced identical
Rust for this fixture to the signed 2a2cd3e CLI. The [driver](../scripts/bench-counted.sh)
compiled one unsigned XOR reduction with Clang 19.1.7 at -O1, then
compiled the same LLVM input natively at -O3 and via generated Rust with
Ohm 1.100.0-18 at -O. All executables used mold on Linux x86-64.

These measurements precede the separate forward-label change.
Each row shows the minimum, median and maximum process CPU milliseconds
across nine launches in rotating order, including startup. The normal
driver runs 10,000 data-dependent reductions of 8,192 to 8,447 elements.
Every executable produced checksum 47,434,000. The exhaustion driver
requires an error on all 16 calls with 100 million fuel units each.

| Workload | Backend | Minimum | Median | Maximum |
| --- | --- | ---: | ---: | ---: |
| Normal | Native | 17.120 | 35.736 | 102.413 |
| Normal | Previous | 23.300 | 33.558 | 107.139 |
| Normal | Counted | 9.048 | 23.815 | 54.446 |
| Exhaustion | Previous | 289.329 | 502.307 | 1203.429 |
| Exhaustion | Counted | 1.256 | 4.486 | 20.040 |

The ordinary ranges overlap substantially on the shared host. They
do not establish a consistent speedup over native code. For insufficient
fuel, work no longer scales with the budget on this path. Source size
increased from 2,700 to 2,986 bytes for the reduction. Larger loop
bodies, pointer accesses and additional strides need separate measurements.


## Default Clang vectorization

Run `CLANG_LEVEL=2 bash scripts/bench-counted.sh` and repeat with 3.
Clang 19.1.7 emitted identical LLVM for this reduction at both levels.
The previous parser rejected a mixed poison vector literal before it
could read the loop PHIs. The [vector extension](vectors.md) resolves
these operands and the XOR reduction. The resulting main loop contains
40 scalar instructions and steps by eight. Its cleanup loop steps by
one. A baseline CLI with the vector extension but only unit-step
counting executed the same input in the ordinary dispatch loop.

| Clang level | Native | Unit-step baseline | Strided | Exhaustion baseline | Exhaustion strided |
| --- | ---: | ---: | ---: | ---: | ---: |
| -O2 | 26.784 | 67.396 | 22.701 | 302.440 | 3.646 |
| -O3 | 20.023 | 91.521 | 42.500 | 386.475 | 4.408 |

Values are median process CPU milliseconds over nine runs with the same
drivers and checksum as above. The two levels also serve as a noise
check. The elapsed work of rejecting unreachable or over-budget loops
does not scale with the supplied budget. The normal timings remain
sensitive to shared-host load and compiler decisions.
