"""Check production unsigned comparison simplification against the runtime predicates."""
from pathlib import Path
import re

opt = Path("src/opt.rs").read_text()
runtime = Path("src/runtime.rs").read_text()


def capture(text, pattern):
    matches = re.findall(pattern, text, re.MULTILINE | re.DOTALL)
    if len(matches) != 1:
        raise SystemExit(f"Review extraction of {pattern}")
    return matches[0]


guard, action = capture(
    opt, r"Cmp\(dst, ref op, _, Reg\(r\), Imm\(k\)\) if ([^\n]+) => \{\n"
         r" +let bit = match op.as_str\(\) \{(.*?)\n +\};\n"
         r" +\*inst = Select\(dst, Imm\(1\), Imm\(bit\), Imm\(bit\)\);\n"
         r" +changed \+= 1;",
)
names = ("ult", "ule", "ne", "uge", "ugt", "eq")
if sorted(re.findall(r'"(\w+)"', action)) != sorted(names) or action.count("_ => continue,") != 1:
    raise SystemExit("Review the rewritten predicates and fallback")
# Intern opcodes as distinct tags. The wildcard leaves the instruction unchanged.
action = action.replace("_ => continue,", "_ => return None,")
arms = []
for name in names:
    label = name.capitalize()
    action = action.replace(f'"{name}"', label)
    expr = capture(runtime, rf'^        "{name}" => (a [=<>!]+ b),$')
    arms.append(f"        {label} => {expr},")
print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;
verus! {
#[derive(PartialEq, Eq, Structural, Clone, Copy)]
enum Op { Ult, Ule, Ne, Uge, Ugt, Eq, Other }
use Op::*;
spec fn compare(op: Op, a: u64, b: u64) -> bool {
    match op {
""" + "\n".join(arms) + """
        Other => false,
    }
}

fn replacement(high: &[u64], r: usize, k: u64, op: Op) -> (v: Option<u64>)
    requires r < high.len(),
    ensures
        v is Some <==> high@[r as int] < k && op != Other,
        v is Some ==> forall|a:u64| a <= high@[r as int] ==>
            #[trigger] compare(op,a,k) == (v->Some_0 == 1),
        v is Some ==> v->Some_0 <= 1,
{
    if """ + guard + """ {
        let bit = match op {
""" + action + """
        };
        Some(bit)
    } else {
        None
    }
}
}
fn main() {}
""")
