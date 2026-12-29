# Counted scalar loops

[The scalar backend](../src/dag.rs) visits blocks in reverse postorder.
A normal backward edge restarts its scan. [Counted loops](../src/counted.rs)
replace eligible self-edges with a Rust range and one fuel test. They can
use the existing small-body inlining policy if no other backward edge
remains. A function with an unrecognized cycle retains the outer dispatch
loop.

## Eligibility

The block must have at most 32 lowered instructions, including a PHI
whose backedge input adds or subtracts one from that same PHI. The
step may use a literal minus one. The comparison immediately before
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

For width w, let m = 2^w, x be the entry PHI, and z the fixed limit.
The number of taken backedges is the least nonnegative residue modulo m
of z - x for increments, or x - z for decrements. Subtract one before
taking the residue if the branch compares the stepped value. Both
subtractions use wrapping u64 operations and the final width mask.

If B is the number of taken backedges and C the positive block cost,
the loop needs B + 1 visits. This can be 2^64. Before forming that sum
the generated code checks B < fuel / C. Success proves both the sum
and its product with C fit u64. Failure immediately reports fuel
exhaustion and leaves fuel modulo C, as repeated charges would do.
No writes or traps can precede that failure within the block.

On each taken backedge the backend stages all PHI values before writing
any destinations. The last visit is emitted separately without a PHI
update, so the exit edge reads the original last-iteration registers.
This duplicates the block's computation once. The 32-instruction cutoff
bounds source growth.

## Verification

Run `verus proofs/counted.rs` with the pinned verifier. The [model](../proofs/counted.rs)
verified 10 obligations with zero errors. It proves the first equality
visit for every modulus greater than one, both step directions and both
observation points, as well as the fuel guard, arithmetic bounds and
failure residue. It uses mathematical indices, normalized endpoints,
a constant limit and a positive constant cost. The recognizer, the
correspondence of Rust masks to integer residues and preservation of
arbitrary block bodies are separate obligations.

Run `cargo test --locked --test counted_loops` with the local Ohm
frontend or CI Cargo. [The tests](../tests/counted_loops.rs) check
28,160 combinations of step encoding, observation point, i3 endpoints
and fuel with simultaneous PHI swaps. They also cover a 2^64-visit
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
bodies, pointer accesses and non-unit strides need separate measurements.
