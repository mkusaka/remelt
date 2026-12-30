"""Check the actual function token and both depth guards in Verus."""
import json
from pathlib import Path
import re


def capture(file, pattern):
    matches = re.findall(pattern, Path(file).read_text(encoding="utf-8"), re.MULTILINE)
    if len(matches) != 1:
        raise SystemExit(f"Review the dispatch extraction site in {file}")
    return matches[0]


token = capture(
    "src/lib.rs",
    r"^pub\(crate\) fn function_token\(id: usize\) -> u64 \{\n    ([^{};\n]+)\n\}$",
)
guard = capture(
    "src/interpreter.rs",
    r'^ +([ ]*Call\(\.\.\) \| Indirect\(\.\.\) if [^\n]+ => return Err\("call depth"\),)'
    r'\n +Indirect\(d, ptr, targets, vs\) => \{\n +let fid = targets\n',
)
# Verus disallows a guard on an or-pattern. Duplicate the same guard and
# error expression for the two disjoint variants in source order.
patterns, suffix = guard.split(" if ", 1)
guard = "\n        ".join(arm + " if " + suffix for arm in patterns.split(" | "))
literal = capture(
    "src/codegen.rs",
    r'^ +s\.push_str\(("if callers\.len\(\)[^\n]+")\);\n'
    r' +if let Indirect\(_,ptr,targets,_\) \| Invoke\(_,crate::InvokeTarget::Callback\(ptr,targets\),_,_,_\)=inst \{\n',
)
emitted = json.loads(literal)
if not re.fullmatch(r'if callers\.len\(\) [^{}\n]+ \{ return Err\("call depth"\); \}\n', emitted):
    raise SystemExit("Review the emitted depth guard and error")

# Retain both match alternatives and project caller frames to their count.
# Success means control reaches the call logic following the guard.
print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

enum Inst { Call(u8), Indirect(u8) }
use Inst::*;

fn interpreter_guard(inst: Inst, depth: usize) -> (r: Result<(), &'static str>)
    ensures r is Err <==> depth >= 63,
            r is Ok <==> depth + 1 < 64,
{
    match inst {
        INTERPRETER
        _ => Ok(()),
    }
}

fn emitted_guard(callers: &[u8]) -> (r: Result<(), &'static str>)
    ensures r is Err <==> callers.len() >= 63,
            r is Ok <==> callers.len() + 1 < 64,
{
    EMITTED
    Ok(())
}

fn function_token(id: usize) -> (r: u64)
    requires id < 1024,
    ensures r >> 32 == 0xb0000000 + id,
            r & 0xffffffff == 0,
{
    let value = TOKEN;
    let high = 0xb0000000u64 + id as u64;
    assert(value == high << 32);
    assert(value >> 32 == high) by(bit_vector)
        requires value == high << 32, high <= 0xffffffff;
    assert(value & 0xffffffff == 0) by(bit_vector)
        requires value == high << 32;
    value
}

}
fn main() {}
""".replace("INTERPRETER", guard).replace("EMITTED", emitted).replace("TOKEN", token))
