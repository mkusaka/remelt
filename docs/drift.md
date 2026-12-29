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
