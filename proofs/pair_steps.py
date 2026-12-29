"""Check the real unpromoted four-block Clang -O0 emission with Z3."""

from copy import deepcopy
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
LOOP = "    loop {\n        let r = &mut fr.regs;\n        match fr.pc {\n"
END = '\n            _ => return Err("invalid block"),\n        }\n    }\n}'
ENTRY = """fn execute(name: &str, args: &[u64], m: &mut Machine) -> Trap<u64> {
    if m.first_entry() { install(m)?; }
    let mut callers = Vec::<Frame>::new();
    let mut phis = Vec::<(usize,u64)>::new();
    let mut fr = match name {
"pair" => {
if args.len() != 2 { return Err("argument count"); }
let mut entry = Frame::new(0, 25, m.mark());
entry.regs[0] = args[0] & mask(8);
entry.regs[1] = args[1] & mask(8);
entry
},

        _ => return Err("unknown function"),
    };
"""
ROUTE = """pub fn run(name: &str, args: &[u64], fuel: u64) -> Result<u64, String> {
    let mut remaining=fuel;
    if let Some(value)=direct(name,args,&mut remaining){return value.map_err(String::from)}
    dispatch(name,args,fuel)
}

fn dispatch(name:&str,args:&[u64],fuel:u64)->Result<u64,String>{
    execute(name, args, &mut Machine::new(fuel)).map_err(String::from)
}"""


def emit(compiler):
    # Share the exact C spelling with the native differential and Kani runs.
    script = (ROOT / "scripts/prove-c-pair.sh").read_text()
    _, fixture = script.split("cat > pair.c <<'C'\n")
    source, end, _ = fixture.partition("\nC\n")
    if not end or "#ifdef BRANCH" not in source:
        raise ValueError("review the C branch fixture")
    with tempfile.TemporaryDirectory() as tmp:
        Path(tmp, "pair.c").write_text(source + "\n")
        subprocess.run([os.getenv("CLANG", "clang"), "-O0", "-DBRANCH", "-S",
                        "-emit-llvm", "pair.c", "-o", "input.ll"], cwd=tmp, check=True)
        return subprocess.check_output([str(Path(compiler).resolve()), "emit", "input.ll"],
                                       cwd=tmp, text=True)


def blocks(source):
    prefix, loop = source.split(LOOP)
    runtime = (ROOT / "src/runtime.rs").read_text().split("#[cfg(test)]")[0]
    head = runtime.split("pub(crate) struct Machine", 1)[0]
    helpers = runtime[runtime.index("pub(crate) fn mask("):]
    index = (ROOT / "src/leaf_index.rs").read_text()
    leaf = (ROOT / "src/leaf.rs").read_text()
    anchors = [
        ROUTE, head + "const STACK_SLOTS: usize = 3;\n" + index + leaf + helpers,
        "regs: [u64; 25],", "regs: [0; 25],",
        'fn direct(name:&str,args:&[u64],fuel:&mut u64)->Option<Trap<u64>>{match name {\n_=>None,}}',
        'fn install(m: &mut Machine) -> Trap<()> {\nOk(())}',
        'pc: (id, 0, 0),',
        'const MEMORY_LIMIT: usize = 16 * 1024 * 1024;',
        'const ALLOCATION_LIMIT: usize = 65536;',
        'u64::MAX.checked_shr(64u32.saturating_sub(w)).unwrap_or(0)',
        'let shift = 64 - w.clamp(1, 64);\n    ((v << shift) as i64) >> shift',
    ]
    if not prefix.endswith(ENTRY) or any(prefix.count(a) != 1 for a in anchors):
        raise ValueError("review pair entry, routing or runtime correspondence")
    text, tail = loop.split(END)
    pattern = r"\(0,(\d+),0\) => \{\n(.*?)\n\},\n"
    arms = re.findall(pattern, text, re.S)
    if tail.strip() or re.sub(pattern, "", text, flags=re.S).strip():
        raise ValueError("unrecognized dispatcher text")
    if [i for i, _ in arms] != ["0", "1", "2", "3"]:
        raise ValueError("expected four complete dispatcher arms")
    return [body.splitlines() for _, body in arms]


def bv(number):
    if not 0 <= int(number) < 2**64:
        raise ValueError("word outside u64")
    return f"(_ bv{number} 64)"


def mask(word, width):
    if not 1 <= int(width) <= 64:
        raise ValueError("invalid scalar mask")
    return f"(bvand {word} {bv((1 << int(width)) - 1)})"


def signed(word, width):
    if not 1 <= int(width) <= 64:
        raise ValueError("invalid signed width")
    return f"((_ sign_extend {64-int(width)}) ((_ extract {int(width)-1} 0) {word}))"


def execute(lines, regs, slots, cost):
    charge = re.fullmatch(r"m\.charge\((\d+)\)\?;", lines[0])
    if not charge:
        raise ValueError("missing block charge")
    cost += int(charge[1])
    for line in lines[1:]:
        if m := re.fullmatch(r"m\.store\(r\[(\d+)\], 8, r\[(\d+)\]\)\?;", line):
            slot = regs[m[1]]
            if slot not in slots:
                raise ValueError("invalid store")
            slots[slot] = mask(regs[m[2]], 8)
            continue
        assignment = re.fullmatch(r"r\[(\d+)\] = (.*);", line)
        if not assignment:
            raise ValueError("unsupported statement")
        dst, rhs = assignment.groups()
        if dst in regs or int(dst) >= 25:
            raise ValueError("invalid register assignment")
        if rhs == "m.alloc(1)?":
            if len(slots) >= 3:
                raise ValueError("unexpected extra allocation")
            expr = bv((len(slots) + 1) << 32)
            slots[expr] = None
        elif m := re.fullmatch(r"m\.load\(r\[(\d+)\], 8\)\?", rhs):
            expr = slots[regs[m[1]]]
            if expr is None:
                raise ValueError("uninitialized byte")
        elif m := re.fullmatch(r"r\[(\d+)\] & mask\((\d+)\)", rhs):
            expr = mask(regs[m[1]], m[2])
        elif m := re.fullmatch(r"r\[(\d+)\]\.wrapping_add\(r\[(\d+)\]\) & mask\((\d+)\)", rhs):
            expr = mask(f"(bvadd {regs[m[1]]} {regs[m[2]]})", m[3])
        elif m := re.fullmatch(r"\(r\[(\d+)\] \^ (\d+)u64\) & mask\((\d+)\)", rhs):
            expr = mask(f"(bvxor {regs[m[1]]} {bv(m[2])})", m[3])
        elif m := re.fullmatch(r"u64::from\(signed\(r\[(\d+)\], (\d+)\) < "
                               r"signed\(r\[(\d+)\], (\d+)\)\)", rhs):
            a, b = signed(regs[m[1]], m[2]), signed(regs[m[3]], m[4])
            expr = f"(ite (bvslt {a} {b}) {bv(1)} {bv(0)})"
        else:
            raise ValueError("unknown assignment expression")
        regs[dst] = expr
    return regs, slots, cost


def query(source):
    body = blocks(source)
    start = execute(body[0][:-1], {"0": mask("x", 8), "1": mask("y", 8)}, {}, 0)
    if len(start[1]) != 3:
        raise ValueError("expected three private bytes")
    branch = re.fullmatch(r"fr\.prev = 0; fr\.pc = \(0,if r\[(\d+)\] != 0 "
                          r"\{ (\d+) \} else \{ (\d+) \},0\);", body[0][-1])
    if not branch or set(branch.groups()[1:]) != {"1", "2"}:
        raise ValueError("unexpected branch targets")
    choice = f"(distinct {start[0][branch[1]]} {bv(0)})"
    if body[3][-3:] != [
        "m.restore(fr.mark);",
        "let Some(parent) = callers.pop() else {return Ok(result);};",
        "fr = parent; if let Some(d) = fr.destination {fr.regs[d] = result;}",
    ]:
        raise ValueError("return continuation changed")
    result = re.fullmatch(r"let result = r\[(\d+)\] & mask\((\d+)\);", body[3][-4])
    if not result:
        raise ValueError("bad return")
    values, costs = [], []
    for i in map(int, branch.groups()[1:]):
        if body[i][-1] != f"fr.prev = {i}; fr.pc = (0,3,0);":
            raise ValueError("unexpected join edge")
        state = execute(body[i][:-1], *deepcopy(start))
        regs, _, cost = execute(body[3][:-4], *state)
        values.append(mask(regs[result[1]], result[2]))
        costs.append(bv(cost))
    # All charges are nonnegative. The path succeeds iff the sum fits
    # the budget, since every byte access was validated above.
    return f"""
(set-logic QF_BV)
(declare-const x (_ BitVec 64))
(declare-const y (_ BitVec 64))
(declare-const fuel (_ BitVec 64))
(define-fun a () (_ BitVec 8) ((_ extract 7 0) x))
(define-fun b () (_ BitVec 8) ((_ extract 7 0) y))
(define-fun expected () (_ BitVec 64) ((_ zero_extend 56) (bvxor (bvadd a b) (ite (bvult a b) #x5a #x3c))))
(define-fun actual () (_ BitVec 64) (ite {choice} {values[0]} {values[1]}))
(define-fun ok () Bool (bvuge fuel (ite {choice} {costs[0]} {costs[1]})))
(assert (or (distinct ok (bvuge fuel {bv(26)})) (and ok (distinct expected actual))))
(check-sat)
"""


def main(compiler, z3):
    src = emit(compiler)
    for label, rewrite, expected in [
        ("unpromoted pair", src, "unsat"),
        ("xor", src.replace(" ^ 90u64", " ^ 91u64"), "sat"),
        ("fuel", src.replace("m.charge(6)?;", "m.charge(5)?;", 1), "sat"),
        ("slot", src.replace("r[24] = m.load(r[4]", "r[24] = m.load(r[2]"), "sat"),
        ("edge", src.replace("{ 1 } else { 2 }", "{ 2 } else { 1 }"), "sat"),
    ]:
        got = subprocess.check_output([z3, "-in"], input=query(rewrite), text=True, timeout=20)
        if got.strip() != expected:
            raise ValueError(f"{label}: expected {expected}, got {got}")
    print("Unpromoted pair verified across both branches and all budgets, four controls rejected")


if __name__ == "__main__":
    main(*sys.argv[1:])
