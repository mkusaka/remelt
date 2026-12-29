# Speculative shift and unsigned narrowing

Run `bash scripts/prove-shift.sh` with Kani installed. The script builds
Remelt using the selected Cargo frontend unless `REMELT` names a prebuilt
binary. Set `KANI` to override the default `kani` executable. It creates two
Rust modules from the same LLVM fixture and checks the public fixed-arity
entry of each against an independent specification using Rust's checked
shift. The second emission uses `--opt`.

The fixture zero-extends an eight-bit value and compares it with 256.
The script checks that the comparison is present before optimization and
absent afterward. This source-shape check depends on the emitter's spelling.
The symbolic assertions check the resulting behavior.

| Input condition | Expected outcome |
| --- | --- |
| Fuel below 12 | Error, without checking the diagnostic |
| Enough fuel, count below 8 | Left shift truncated to a byte |
| Enough fuel, oversized count, protection enabled | Select the sentinel 113 |
| Enough fuel, oversized count, protection disabled | Freeze the selected poison to zero |

The cost is nine guest instructions plus three instructions introduced by
poison lowering. The nonzero sentinel distinguishes ignoring poison on an
unselected arm from consuming it through `freeze`. Zero is Remelt's
deterministic choice for a frozen poison value.

The harness ranges over all byte operands, all byte counts, both protection
flags and every 64-bit initial fuel value. It uses an unwind bound of 12.
This evidence applies to a single straight-line fixture. It does not establish
correctness of all optimization rewrites or other poison propagation paths.
See the [Lua VM comparison](compat-vm.md) for a related native experiment.

## Local evidence

LLVM 19.1.7 assembled the input successfully. A separate local Rust
executable enumerated both emissions, all 65,536 operand and count pairs,
both protection flags and the two budgets 11 and 12. All 524,288 calls
matched the expected value or exact fuel error. This finite test covers
only the two budgets surrounding the threshold.

Kani 0.69.0 with CBMC 6.11.0 verified `speculative_shift` locally with
zero failed checks out of 381 and 21 unreachable. It reported unsupported
caller location and foreign function constructs in the compilation unit.
The verified harness did not reach them. The script compares success and
returned bits via `Result::ok`. The separate executable checks the error
text at budget 11.
