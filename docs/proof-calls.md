# Indirect calls and continuations

Run `verus proofs/calls.rs` from the repository root. Verus
`0.2026.12.27.fb52791` reported **20 verified, 0 errors** for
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

## Extracted recursive interpreter path

[The Verus extractor](../proofs/recursive.py) specializes the interpreter
to a function with no arguments, one block and two instructions. The
first instruction calls the same function with no operands or destination,
and the second is a void return. The initial machine has no globals to
install. For every u64 fuel budget and every starting depth below 64,
the path terminates with exactly one of these errors.

- Below `2 * (64 - depth)` units it reports `out of fuel`. The remaining
  budget is the initial budget modulo two.
- At or above this threshold it reports `call depth`. The remaining budget
  is the initial budget minus the threshold.

Verus checked three functions. The executable witness constructs the
fixture at depth 62 and verifies the four-unit boundary for arbitrary
fuel. It prevents an impossible input predicate from making the recursive
claim vacuous.

The extractor reads the production instruction variants, fuel charge
body, function lookup, argument count check, initial program counter,
block lookup, block charge, start index, direct-call guard and recursive
call with error propagation. The proof uses projected data structures
and follows only the path to the first instruction. It skips empty
argument and PHI processing, substitutes an empty argument vector for
the empty iterator result and splits the direct arm from the shared
guard. An error prevents reaching the destination write or return.
Correctness of this specialization requires reviewing the extraction
against the interpreter. The proof does not check other opcodes, allocator
behavior, native stack limits or generic interpreter equivalence.

Three local negative controls changed the production interpreter in
temporary copies. Lowering the depth limit from 63 to 62, charging a
single unit per block and leaving depth unchanged at the recursive call
each caused verification to fail after extraction.

## Direct call boundary in a projected evaluator

The standalone Kani harness `recursive_call_boundary` uses one function
whose only block is a direct self-call followed by a void return. It starts
at depth 62 and quantifies over every initial u64 fuel budget. The first
two-unit charge fails for budgets 0 and 1. The recursive charge fails for
budgets 2 and 3. At least four units must produce the call-depth error.
The remaining fuel is checked in every case. Unwinding assertions remain
enabled at bound 14.

The extractor keeps the evaluator signature, function lookup, argument
count check, block lookup, charge, instruction dispatch header, depth
guard, recursive direct-call arm and missing-terminator error. It copies
`Machine::charge` directly from the runtime. Empty argument and register
lists and the fixed block use arrays. The machine contains only fuel.
No entry initialization, stack marks, PHIs or other instructions are
needed on this path. The projected evaluator asserts a nonzero depth,
and any attempt to read an operand or execute a non-call instruction
fails verification. The call arm still builds the argument vector,
invokes the evaluator recursively and propagates its error.

This verifies the extracted control path under those assumptions. It
does not check the omitted setup, general interpreter, allocator, other
instructions, ordinary returns, parser or arbitrary guest modules.

## Correspondence and resource limits

[The replay](../scripts/prove-interpreter.sh) also builds the unmodified
evaluator and runtime with a test driver. It checks all 64 starting
depths with budgets 0 through 129 and u64::MAX. For each of the 8,384
cases, the driver checks the error, spends the expected remaining fuel
and requires the next unit charge to fail. This is a finite execution
test. The universal fuel result above applies to the extracted path.

An unrestricted whole-crate Kani run on the same fixture is a separate
experiment. The local default solver was interrupted under memory pressure.
A local path-exploration trial exhausted a 1,900,000 KiB address-space
limit. Hosted runs with unwind 10 hit the 60-minute job timeout and
a run with unwind 4 ended when its runner stopped. These are inconclusive.
The smaller extracted path exposed a separate bound issue. With unwind
10 the solver rejected the loop in the error string comparison. At
unwind 14 the comparison and fuel checks passed. Changing the depth
guard to 62 in a temporary source copy failed both error and fuel checks.

## Guest exception transfer

The handler model uses a sequence ordered from oldest to newest and a
cursor counting unexamined callers. The initial suffix is empty.
At each unwind step a missing handler extends the scanned suffix by one.
A present handler is the unique nearest target, and an exhausted search
implies there was no handler. Transferring control to that block starts
at instruction zero and clears the result destination. The saved registers,
function, predecessor and stack mark are preserved. These are local
invariants for arbitrary sequences. They do not prove the parser supplies
the correct target, or that every saved entry is restored by the machine.

The [generated proof](../scripts/prove-generated.sh) emits a conditional
throw with a local cleanup, resume and caller catch. It checks both entry
points with either branch, any input word and any fuel budget. Normal
return costs two units directly and four through the caller. A throw
costs eleven directly, including the four-byte allocation, and nineteen
through the caller. A completed catch returns the low 32 bits and frees
the payload. Direct propagation retains the pending object. Exhaustion
before either threshold must propagate as a fuel trap.

The Kani projection keeps emitted dispatch arms, payload tagging, selector matching and charge subtraction.
It bounds storage to ten registers per frame, one suspended caller and
one heap word. There are no globals, PHIs or stack allocations. It
specializes identity casts and zero offsets. The same contract runs on
the complete emitted runtime for 440 combinations of entry, branch,
word and budget. This fixture does not establish arbitrary C++ exception
matching, destructors or equivalence of the full interpreter and emitter.

A second harness extracts the same tagging and landing-pad code. It checks
all incoming byte sizes and tag values for a live four-byte allocation,
including attempted retagging. For valid tags it compares all 16-bit
masks and the three clause fallbacks against a table of 15 single-bit
constants. A miss without cleanup must retain the pending object.
A match, cleanup or catch-all must clear it and preserve the stored tag.
Missing and untagged objects must return an error. This projection assumes
the pointer names the live slot and leaves heap lookup to separate tests.
A separate eight-byte slot checks the extracted catch adjustment for
every tag and guest word. Only tag 15 may return the stored pointer.
The arithmetic cases must return the address of the slot.
