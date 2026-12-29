#!/usr/bin/env bash
# Project the final two empty direct-call frames onto a fixed instruction array.
set -euo pipefail
cd "$(dirname "$0")/.."
verifier=$(command -v "${KANI:-kani}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 - "$work/proof.rs" <<'PY'
from pathlib import Path
import sys

runtime = Path("src/runtime.rs").read_text()
interpreter = Path("src/interpreter.rs").read_text()


def section(text, first, after):
    if text.count(first) != 1:
        raise SystemExit(f"Review extraction at {first}")
    start = text.index(first)
    if text.count(after, start) != 1:
        raise SystemExit(f"Review extraction boundary at {after}")
    return text[start:text.index(after, start)]


charge = section(runtime, "    pub(crate) fn charge(", "    fn check_allocation(")
body = section(interpreter, "fn eval(", "fn read(")
# This fixture starts below the entry frame. The only argument and register
# lists are empty. There is no PHI, branch, destination or returning frame.
entry = section(body, "fn eval(", "    if depth == 0 && m.first_entry() {")
args = section(body, "    let f = &module.functions[id];", "    let mut regs =")
block = section(body, "        let block = &f.blocks[pc];", "        let mut start =")
dispatch = section(body, "        for inst in &block[start..] {", "                Nop =>")
guard = section(body, "                Call(..) | Indirect(..) if ", "                Indirect(d, ptr, targets, vs) =>")
call = section(body, "                Call(d, fid, vs) =>", "                Br(_) | Cond(..) =>")
tail = body[body.index('        return Err("missing terminator");'):]
Path(sys.argv[1]).write_text("""
#![forbid(unsafe_code)]
#![allow(dead_code, unused_labels)]
type Trap<T> = Result<T, &'static str>;
struct Machine { fuel: u64 }
impl Machine {
""" + charge + """
}
#[derive(Copy, Clone)]
struct Val;
enum Inst {
    Call(Option<usize>, usize, [Val; 0]),
    Indirect(()),
    Ret(Option<Val>),
}
use Inst::*;
struct Function { args: [u32; 0], blocks: [[Inst; 2]; 1] }
struct Module { functions: [Function; 1] }
fn read(_: &[u64], _: Val) -> u64 { unreachable!() }
""" + entry + """
    assert!(depth != 0);
""" + args + """
    let mut regs = [0u64; 0];
    let pc = 0;
    'blocks: loop {
""" + block + """
        let start = 0;
""" + dispatch + guard + call + """
                _ => unreachable!(),
            }
        }
""" + tail)
PY
cat >> "$work/proof.rs" <<'RS'

#[kani::proof]
#[kani::unwind(14)]
fn recursive_call_boundary() {
    let module = Module {
        functions: [Function {
            args: [],
            blocks: [[Call(None, 0, []), Ret(None)]],
        }],
    };
    let budget: u64 = kani::any();
    let mut m = Machine { fuel: budget };
    let result = eval(&module, 0, &[], &mut m, 62);
    if budget < 4 {
        assert_eq!(result, Err("out of fuel"));
    } else {
        assert_eq!(result, Err("call depth"));
    }
    let spent = if budget < 2 { 0 } else if budget < 4 { 2 } else { 4 };
    assert_eq!(m.fuel, budget - spent);
}
RS
root=$PWD
cd "$work"
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse proof.rs
#!/usr/bin/env bash

# Replay the unmodified evaluator outside the projected proof.
cp -R "$root/src" .
cat >> src/interpreter.rs <<'RS'

pub(crate) fn recursive_sweep() {
    let module = Module {
        globals: vec![],
        writable: vec![],
        functions: vec![crate::Function {
            variadic: false,
            name: String::new(),
            args: vec![],
            ret: 0,
            regs: 0,
            blocks: vec![vec![Call(None, 0, vec![]), Ret(None)]],
        }],
    };
    let mut checks = 0;
    for depth in 0usize..=63 {
        let cost = 2 * (64 - depth) as u64;
        for budget in (0u64..=129).chain([u64::MAX]) {
            let mut m = Machine::new(budget);
            let result = eval(&module, 0, &[], &mut m, depth);
            let (trap, left) = if budget < cost {
                ("out of fuel", budget % 2)
            } else {
                ("call depth", budget - cost)
            };
            assert_eq!(result, Err(trap), "depth={depth} budget={budget}");
            // Spend the exact predicted remainder and require exhaustion.
            assert_eq!(m.charge(left), Ok(()), "depth={depth} budget={budget}");
            assert_eq!(m.charge(1), Err("out of fuel"), "depth={depth} budget={budget}");
            checks += 1;
        }
    }
    assert_eq!(checks, 8384);
    println!("{checks} recursive evaluator cases passed, including exact remaining fuel");
}
RS
printf '\nfn main() { interpreter::recursive_sweep(); }\n' >> src/lib.rs
rustc --edition=2024 --crate-type bin -Funsafe-code -C link-arg=-fuse-ld=mold src/lib.rs -o check
./check
