#!/usr/bin/env bash
# Exercise the real private evaluator at its final two permitted call depths.
set -euo pipefail
cd "$(dirname "$0")/.."
verifier=$(command -v "${KANI:-kani}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp -R src "$work/"
cd "$work"
# The evaluator and all its data structures are unchanged. Reject any
# unexpected use of unrelated runtime operations instead of exploring them.
python3 - <<'CHECK'
from pathlib import Path
import re
path = Path("src/runtime.rs")
pattern = r"^( *)(pub\(crate\) fn (\w+)\([^\n]+?\{).*?^\1\}"
def guard(m):
    if m[3] in ("new", "charge", "mark"):
        return m[0]
    return m[1] + m[2] + ' unreachable!("unexpected runtime operation") }'
path.write_text(re.sub(pattern, guard, path.read_text(), flags=re.M | re.S))
CHECK
cat >> src/interpreter.rs <<'RS'

#[kani::proof]
#[kani::unwind(4)]
fn recursive_call_boundary() {
    let module = Module {
        globals: vec![],
        writable: vec![],
        functions: vec![crate::Function {
            name: String::new(),
            args: vec![],
            ret: 0,
            regs: 0,
            blocks: vec![vec![Call(None, 0, vec![]), Ret(None)]],
        }],
    };
    let budget: u64 = kani::any();
    let mut m = Machine::new(budget);
    let result = eval(&module, 0, &[], &mut m, 62);
    // Teardown of the test fixture is outside the interpreter call.
    std::mem::forget(module);
    std::mem::forget(m);
    if budget < 4 {
        assert_eq!(result, Err("out of fuel"));
    } else {
        assert_eq!(result, Err("call depth"));
    }
}
RS
RUSTFLAGS="--edition=2024 -Aunused" "$verifier" --harness recursive_call_boundary --output-format terse src/lib.rs \
    -Z unstable-options --cbmc-args --paths lifo --symex-cache-dereferences
