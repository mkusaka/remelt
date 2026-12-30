# Tracking LLVM instruction drift

Run `python3 scripts/check-llvm.py` or dispatch **LLVM instruction drift**.
The read-only workflow also runs every Tuesday at 05:23 UTC. It downloads
data over HTTPS without credentials and never compiles or executes upstream
files. It writes diagnostics to the job log and does not modify the inventory.

1. Verify the SHA-256 of [LLVM 19.1.7 Instruction.def](https://github.com/llvm/llvm-project/blob/llvmorg-19.1.7/llvm/include/llvm/IR/Instruction.def).
   Compare IDs, assembly names and families against [coverage.md](coverage.md).
   Exclude internal user instructions. Map `AtomicCmpXchg` to `cmpxchg` and
   `VAArg` to `va_arg`. A digest mismatch, malformed input or inventory
   mismatch fails the job. The Rust contract test checks support examples.
2. Resolve upstream main once via `git ls-remote --refs` over HTTPS.
   A shared runner exhausted the anonymous REST quota during an earlier
   check. The Git query avoids this dependency and requires no API token. Read both the instruction list and the version
   variables from that commit. Report added and removed definition names,
   ignoring renumbering. New names generate a warning. A maintainer must
   check the assembly grammar and semantics before adjusting support.

## Replay

For an offline run, use `python3 scripts/check-llvm.py --snapshot DIR`.
Provide the following files beneath the snapshot directory.

| Relative file | Contents |
| --- | --- |
| `main` | Full 40-character commit SHA |
| `llvmorg-19.1.7/Instruction.def` | Pinned release file, unchanged |
| `<sha>/Instruction.def` | Upstream `llvm/include/llvm/IR/Instruction.def` |
| `<sha>/LLVMVersion.cmake` | Upstream `cmake/Modules/LLVMVersion.cmake` |

A GitHub snapshot of [7246804](https://github.com/llvm/llvm-project/commit/7246804817dcc37df962380b2683c79289593e6a)
reported 24.0.0git and 69 definitions versus 65 in the pinned release. It
added `BitExtract`, `BitInsert`, `CondBr`, `PtrToAddr` and `UncondBr`, and
removed the internal name `Br`. That last change alone does not establish
removal of `br` in assembly. Changes to flags, existing opcode semantics,
intrinsics and bitcode encodings are outside this signal.

## Scalar address and byte operations

These probes track the [development language reference](https://llvm.org/docs/LangRef.html).
They supplement the LLVM 19 inventory. Earlier assemblers may reject
the new instructions before translation.

- The address probe uses integral, flat address spaces 0 and 1 with
  64-bit representation and index widths on x86-64 Linux. It checks
  pointer differences inside the guest address model. The address
  result carries no additional permission to access host memory.
- Register bitcasts support b8, b16, b32 and b64 for scalar fields.
  A select or PHI can merge byte registers with exactly the same type.
  The field operation checks the complete i32 position before shifting.
  An out-of-range field produces deferred poison. The supported payloads
  are scalar integers, floats, doubles and register byte values.
  Byte-typed function signatures, vector fields and pointer payloads
  are outside this implementation.
- The [multiply-high fixture](../tests/new_ir/products.ll) covers signed
  and unsigned i64 products and paired i32 lanes packed into one word.
  Each variant has 4,096 input pairs. The runtime widens before multiplying,
  shifts by the original width and masks the high half. Both intrinsic
  names require their exact input and result widths. The host arithmetic
  tests also cover non-power-of-two scalar widths.

Run `cargo +ohm test --locked --test address_index` locally. The optional
[object comparison](../scripts/compare-new-ir.sh) needs a matching llc
with the field and multiply-high instructions, Clang, mold and an x86-64 Linux host.
Override LLC for a versioned compiler. The local comparison used the
LLVM C API object emitter from snapshot 3aacc49f9571 through an adapter
for the script's file arguments. The default and optimized guest code
each matched 46,593 native values, including 16,384 multiply-high results
plus 512 byte merges and 8,193 signed address
differences. The address fixture also ran with Ohm's LLVM 23.1 backend.
The native driver avoids consuming an out-of-range result.

The [symbolic checker](../proofs/byte_fields.py) reads the generated
register assignments for both compilation modes. For every fitting
integer width it compares the result to a fixed slice specification
for every valid offset and checks the poison guard for all i32 offsets.
The proof models the arithmetic helpers, assumes width-normalized
arguments and sufficient fuel, and does not cover floating reinterpretation,
general program control flow or the native object emitter.
