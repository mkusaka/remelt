#!/usr/bin/env bash
# Exercise the real private evaluator at its final two permitted call depths.
set -euo pipefail
cd "$(dirname "$0")/.."
verifier=$(command -v "${KANI:-kani}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp -R src "$work/"
cd "$work"
cat >> src/interpreter.rs <<'RS'

#[kani::proof]
#[kani::unwind(10)]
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
    if budget < 4 {
        assert_eq!(result, Err("out of fuel"));
    } else {
        assert_eq!(result, Err("call depth"));
    }
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --harness recursive_call_boundary --output-format terse src/lib.rs
