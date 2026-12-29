# Memory state and byte access proofs

[The Verus model](../proofs/memory.rs) checks state transitions and small
executable counterparts of operations in [the runtime](../src/runtime.rs)
and [the buffer adapter](../src/buffer.rs). Run it from the repository
root with a matching Verus toolchain.

```sh
verus proofs/memory.rs
```

Verus 0.2026.12.27.fb52791 on x86-64 Linux reported **29 verified, 0
errors** locally. This is the verifier's count, including separate loop
and termination checks. The proof uses no local axioms, admitted results or
unchecked external bodies.

## Correspondence and assumptions

The reviewed runtime and buffer source Git blob IDs are
`fbb1c253d62f6a39fa0c9e49bc0b5e481c542753` and
`bd5d8660b608e5311c21a15cc1625cfb3ab50b49`. These are review anchors.
The model is maintained separately. Changes to the code require checking
the correspondence again. The interpreter uses these primitives and
the general emitter includes the runtime text in generated programs.

| Production operation | Verified property | Boundary |
| --- | --- | --- |
| `new_id`, `allocate`, global installation | Checked 32-bit increment stops before the global range. Fresh dynamic IDs extend either the ordered stack or heap without aliasing. Distinct IDs give disjoint packed addresses for any offsets. | Heap membership includes writable globals. Read-only slots start at 0x80000000 and writable slots at 0xc0000000. Initial indices must be valid. |
| `restore`, `release` | A stack suffix retires its IDs, preserves the prefix and leaves heap IDs intact. Moving the last dense slot into a hole and repairing its index preserves every surviving identity. | The dense vector starts with distinct IDs. The implementation must update the appropriate stack or heap index as modeled. |
| `heap_free`, `heap_resize` | By induction over arbitrary finite allocation and deletion traces, a retired ID at or below the watermark stays absent. A successful nonzero resize of an existing allocation removes its old ID, preserves the byte prefix and leaves growth uninitialized. | The trace stops at ID exhaustion and does not reset the watermark. The guarantee is within one machine, with valid base pointers for heap operations. |
| `check_allocation`, `charge`, `restore` | Successful allocation respects the 16 MiB live-byte and 65,536-object limits. Replacement charges only the new size against the other live bytes. Popping any suffix subtracts its exact byte sum. Checked fuel subtraction succeeds exactly when affordable. | Sizes and totals use mathematical naturals. Restore begins with correct live totals, including persistent heap and global bytes. The allocation-count precondition in `budget` is for insertion. A resize at an already full object count is outside that lemma. |
| `locate`, `store`, `load` | The executable range check rejects overflow and past-end windows. Byte writes initialize exactly their window. Loads reject a missing byte, preserve initialized bytes and pad the unused high lanes with zero. | Address lookup and write permissions precede these checks. Widths are 1–64 bits. The model takes the masked little-endian prefix as input. A separate bit-vector check verifies full-word lane reconstruction and mask idempotence. |
| `copy` | A valid source snapshot transfers each optional byte, including uninitialized bytes, preserving length and untouched positions. This covers overlapping moves, identical ranges and zero-length writes. The partial-overlap guard matches intersecting unequal ranges. | Assumes standard slice copy semantics and successful range lookup. Read-only source bytes are represented as initialized. Zero-length operations bypass lookup in the runtime. |
| `with_buffer` | The executable two-pass commit first checks all bytes, then writes each output byte. Failure preserves the complete caller slice. Success requires prior completion, sufficient copy-out fuel, matching length and fully initialized data. | The caller slice is exclusively borrowed. Prior argument, allocation, execution and access outcomes are summarized by a boolean. Fuel is the remaining budget at copy-out. |

The byte-window and commit functions use indexed loops in place of
iterator chains. They verify bounds, checked arithmetic, termination and
postconditions in Verus. The sequence and set proofs abstract away the
standard containers, allocator, binary search and the correctness of the
Rust compiler. They do not prove that every runtime call path maintains
the preconditions, or that the LLVM parser and generator are correct.
In particular, the proof gives no cross-invocation pointer guarantee or
protection against a caller forging an integer equal to a live guest
address. Runtime regression tests, generated-code comparisons and
[the source-extracted packing check](../proofs/pack.py) remain separate
evidence.

## Actual runtime harness

Run `bash scripts/prove-buffer.sh` with Kani installed, or set `KANI` to
its standalone driver. [The harness](../scripts/prove-buffer.sh) copies the
reviewed runtime and buffer files into a temporary directory and includes
them unchanged in a standalone Rust unit with unsafe code forbidden.
It calls `with_buffer` with a two-byte caller slice and no extra arguments.
The input bytes, replacement bytes, a trap selector and initial u64 fuel
are symbolic.

The callback reads the original little-endian word, writes a replacement
through `Machine::store` and reads it back. One branch attempts a second
16-bit write one byte past the start. The harness requires success exactly
when this branch is not selected and fuel is at least four. On success it
checks the returned original word and the complete replacement slice.
All error paths must preserve both original caller bytes. The budget
covers two bytes in and two out. The callback performs no separate guest
block charge. This isolates the actual host adapter and memory methods
from code generation and instruction fuel accounting.

The current harness uses unwind 4. On a heavily shared local runner,
Kani 0.69.0 reached CBMC but the default proof attempt exceeded a
420-second wall-clock limit. An earlier attempt with unwind 12 exceeded
480 seconds. Both outcomes are inconclusive. Neither establishes that
the unwind bound suffices or that the assertions hold. The separate
commit-path result below only covers its extracted code.

## Extracted runtime methods

[The method extractor](../proofs/runtime.py) copies the actual bodies
of `Machine::new_id` and `Machine::charge` and the checked global-base
constant. Its reduced machine keeps only the two fields used by these
methods. It fails if either signature or the partition changes. A method
body referencing a newly required field would fail compilation until the
model is updated.

```sh
(
    set -eu
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    python3 proofs/runtime.py > "$work/runtime.rs"
    verus "$work/runtime.rs"
)
```

The local run reported **3 verified, 0 errors**. It checked the exact
success threshold and returned ID, nonwrapping fuel subtraction, unchanged
fuel on error and preservation of the allocation watermark on either
charge outcome. This extraction does not include the caller's ID insertion
or allocation bookkeeping.

## Extracted commit path

Run `bash scripts/prove-commit.sh`. [This script](../scripts/prove-commit.sh)
extracts the runtime charge method and the entire buffer tail following
the successful output access. The extracted Rust uses the production
iterator scan and zip loop. Kani tests four arbitrary original bytes, four
independent optional output bytes, the full range of u64 return values
and the full range of u64 copy-out budgets. Its reduced machine contains
only the fuel field. No caller, allocator or guest execution is included.

The harness checks that the host remains unchanged on insufficient fuel
or any missing output byte, including a missing final byte. On success it
checks all committed bytes and the returned result. It also checks that a
successful charge spends four units even when validation later rejects
uninitialized output, while insufficient fuel leaves the budget unchanged.

Kani 0.69.0 with CBMC 6.11.0 and unwind 5 reported **0 failed out of 543,
6 unreachable**. The solver reported 31.26 seconds locally. Kani warned
about caller-location and foreign-function constructs in the unit. The
verified paths did not reach them. This is a bounded proof with fixed
length, complementary to the arbitrary-length indexed Verus model.
