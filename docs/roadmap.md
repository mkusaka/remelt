# Release gates

Remelt consumes unmodified LLVM IR. Its contract is scoped by the supported input matrix.
A successful build alone is never evidence of equivalence. Keep implementing across
gates, but do not advance a release claim without the evidence below.

| Gate | Deliverable and evidence required |
| --- | --- |
| M0 | Reproducible local Ohm and official Cargo CI builds with mold, lint and test logs |
| M1 | Assembly and bitcode parsing, versioned fixtures and diagnostics |
| M2 | Validated SSA and reference execution, explicit poison, undef and freeze semantics |
| M3 | Bounded memory, initialization, lifetimes, alignment and provenance tests |
| M4 | Standalone safe Rust passing differential execution |
| M5 | Instruction inventory with tests for every supported variant |
| M6 | Explicit ABI, linking, host capabilities and portable library shims |
| M7 | Unpatched upstream compression, parsing and VM suites, with exact revisions |
| M8 | Property, fuzz, mutation and differential results with minimized regressions |
| M9 | Proof manifest with assumptions, bounds, and implementation correspondence |
| M10 | Resource accounting and documented isolation boundary for each mode |
| M11 | Proven promotion of nonescaping memory, range and alias analysis |
| M12 | Structured control flow, specialization and native performance comparisons |
| M13 | Translation throughput, compiler cost and peak RSS baselines |
| M14 | Multi-platform CI, dependency and upstream drift checks |
| M15 | Reproducible signed artifacts, compatibility and security policy, no unexplained mismatches |

## Decision record

Use a single dependency-free crate with internal stage boundaries until the IR stabilizes.
A checked virtual address representation preserves byte access without manufacturing
Rust references. Share primitive operations between evaluation and code generation,
and use native execution as an independent oracle because shared bugs can otherwise agree.
Keep a block dispatcher for arbitrary edges and parallel PHI assignment. Optimize only
with explicit preconditions. Preserve fuel cost so optimized and baseline execution agree
on exhaustion. No native pointer or external symbol fallback is allowed.

## Deferral policy

Stop a broken translation path immediately on a wrong result. Keep unrelated paths moving.
Record the input, expected and actual behavior, owner stage, risk, workaround and regression
test for each deferred item. Distinguish missing support from an upstream defect. Never
classify a discrepancy as upstream without a standalone reproducer.
