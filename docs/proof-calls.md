# Indirect calls and continuations

Run `verus proofs/calls.rs` from the repository root. Verus
`0.2026.12.27.fb52791` reported **16 verified, 0 errors** for
[the model](../proofs/calls.rs), including helper obligations.

The premise-free `callback_witness` exercises a nonempty saved stack,
a two-target list, a return into the second register and depth exhaustion.

## Function tokens

[Function IDs](../src/lib.rs) occupy the high 32 bits of a token with
a zero low word. The bit-vector proof recovers both words after packing.
The arithmetic proof shows injectivity, a nonzero u64 result and
disjointness from any 32-bit offset in these installed data slots.

| Kind | High word |
| --- | --- |
| Dynamic | 1 through 0x7fffffff |
| Read-only | 0x80000000 plus a slot below 1024 |
| Function | 0xb0000000 plus an ID below 1024 |
| Writable | 0xc0000000 plus a slot below 1024 |

The [runtime](../src/runtime.rs) routes the broader range starting at
0x80000000 and ending before 0xc0000000 through the read-only lookup.
Function slots lie within this range, but their array index is at least
1024 and cannot address an installed global under the parser cap.

## Dispatch

`exact` proves by induction over any target list that lookup succeeds
with ID f exactly when f is listed and the supplied value equals its
token. Therefore ordering cannot select a different ID. `call_guard`
checks depth first, matching the [interpreter](../src/interpreter.rs)
and [generated dispatcher](../src/codegen.rs). With 63 saved callers,
the current frame is the 64th. Even an unknown token then produces the
depth error. At smaller depths a missing token produces the target error.

The proof assumes the [parser](../src/parser.rs) built the correct list
of matching calling conventions, argument types and return types. Guest
integers can encode valid tokens. The guarantee is membership in that
list, with no claim of provenance or unforgeability.

## Continuations

`push_pop` proves that saving a caller with an in-range optional
destination preserves the stack bound. Popping it after a successful
child return restores the previous stack, function, block, predecessor
and saved allocation mark. Execution resumes at the next instruction.
Exactly the designated register receives the supplied result, or all
registers are preserved for a void call. `restore` proves preservation
of valid pending frames when any nonempty stack unwinds one level.

These statements assume a valid continuation position and an already
masked return value. They do not prove correct argument transfer, actual
memory restoration, trap unwinding or translation of the full call graph.

## Checks extracted from production code

The [dispatch extractor](../proofs/dispatch.py) produced **5 verified,
0 errors** with the same Verus version. Replay from the repository root.

```bash
(
set -eu
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 proofs/dispatch.py > "$work/dispatch.rs"
verus "$work/dispatch.rs"
)
```

The executable Verus wrapper evaluates the expression from
[function_token](../src/lib.rs) on every ID below 1024 and proves that
its high word is 0xb0000000 plus the ID and its low word is zero.
The guard wrappers check the interpreter's match guard and the emitter's
decoded Rust string before the indirect lookup. Both reject exactly when
the depth or saved caller count is at least 63.

Verus does not accept a match guard on an or-pattern. The extractor
splits the two disjoint variants into separate arms with the same extracted
guard and error expression. It projects unused instruction payloads and
saved frames to bytes. Success represents continuing past the guard.
The extractor checks the error text and adjacent lookup site. The proof
checks the result variant and assumes that interpreter depth equals the
number of saved callers. It does not establish that relation by executing
the dispatch loop.

## Recursion and fuel

For a direct self-call with a positive fixed block cost and no earlier
effects, `charge_order` proves by induction that the depth error is
reached exactly when the budget covers all remaining charges, including
the block attempting the forbidden call. The alternative is fuel exhaustion.
For the two-instruction block containing the call and a return, this takes
four units starting at depth 62 and 128 units from entry. The result
covers every u64 fuel value.

The [Kani replay](../scripts/prove-interpreter.sh) appends a private
harness to an unchanged copy of the interpreter. It executes the actual
evaluator with the two-instruction self-call at depth 62 for arbitrary
u64 fuel. It checks the exact error returned on either side of the
four-unit threshold with unwinding assertions enabled. It does not
check every recursive program or execute all 64 frames.

A local run was interrupted under memory pressure. A second run with
path exploration and an explicit virtual memory cap of 1,900,000 KiB
exhausted that local budget. CI runs the ordinary solver without this
cap and reports peak resident memory. Only a successful verification
job on the corresponding commit is evidence for this harness.

The first two hosted runs with unwind 10 spent more than 14 minutes
in the Kani step. The dedicated replay uses unwind 4 because this input
enters two frames and has no control-flow back edge. The bound also
applies to library code. Insufficient unwinding fails verification.

The unmodified full-crate attempt at unwind 10 reached the hosted time
limit. A runner shutdown interrupted the first attempt at unwind 4.
Neither produced a counterexample or proof. The replay now explores
paths depth first. It retains the original evaluator and concrete types,
and the actual runtime constructor, fuel charge and stack mark. In the
temporary copy every other public crate-level runtime helper is replaced
with a panic. Reaching even one such helper fails the proof. There are
no assumptions about whether those calls occur. The two fixture objects
are forgotten after the call, so their final destructors are out of scope.
