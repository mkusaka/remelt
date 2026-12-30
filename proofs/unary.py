"""Match emitted integer unary entries and check padding arithmetic for every width."""
from pathlib import Path
import subprocess
import sys
import tempfile

from validate import Formula, Word, bv, extend, low, require, unary

METHODS = {"ctlz":"leading_zeros", "cttz":"trailing_zeros", "ctpop":"count_ones",
           "bitreverse":"reverse_bits", "bswap":"swap_bytes"}


def cases():
    for width in range(1,65):
        for op in METHODS:
            if op != "bswap" or width % 16 == 0:
                yield width, op


def fixture(width, op):
    ty = f"i{width}"
    name = f"@llvm.{op}.{ty}"
    flag = op in ("ctlz", "cttz")
    param = ", i1 immarg" if flag else ""
    arg = ", i1 false" if flag else ""
    return (f"declare {ty} {name}({ty}{param})\n"
            f"define {ty} @{op}_{width}({ty} %a) {{\n"
            f" %r = call {ty} {name}({ty} %a{arg})\n ret {ty} %r\n}}\n")


def body(width, op):
    if width in (8,16,32,64):
        operand = f"r[0] as u{width}"
        adjustment = ""
    else:
        operand = f"r[0] & mask({width})"
        adjustment = {"ctlz":f" - {64-width}", "cttz":f".min({width})",
                      "ctpop":""}.get(op, f" >> {64-width}")
    return (
        "args:&[u64;1], fuel:u64)->Result<u64,&'static str>{\n"
        'if fuel < 2 { return Err("out of fuel"); }\n'
        'let mut r = [0u64; 2];\n'
        f'r[0] = args[0] & mask({width});\n'
        f'r[1] = u64::from(({operand}).{METHODS[op]}(){adjustment});\n'
        f'return Ok(r[1] & mask({width}));'
    )


def check_source(code, group):
    require(code.count("pub fn entry_") == len(group), "incomplete unary entry set")
    for i, (w, op) in enumerate(group):
        actual = code.split(f"pub fn entry_{i}(",1)[1].split("\n}",1)[0]
        require(actual == body(w, op), f"unexpected {op} i{w} body: {actual}")


def query(w):
    f = Formula()
    f.lines.append("(declare-const input_word (_ BitVec 64))")
    src = Word(w, low("input_word",w))
    padded = f.word(64,extend(src.bits,64-w))
    errors = []
    for op in METHODS:
        if op == "bswap" and w%16:
            continue
        flag = "false" if op in ("ctlz","cttz") else None
        want = unary(f,op,src,flag).bits
        result = unary(f,op,padded,flag).bits
        if op == "ctlz":
            # Rust performs the subtraction in u32. Check the subtraction
            # precondition as well as its result, even in debug builds.
            errors.append(f"(bvult {result} {bv(64-w,64)})")
            result = f"(bvsub {result} {bv(64-w,64)})"
        elif op == "cttz":
            result = f"(ite (bvugt {result} {bv(w,64)}) {bv(w,64)} {result})"
        elif op in ("bitreverse","bswap"):
            result = f"(bvlshr {result} {bv(64-w,64)})"
        errors.append(f"(distinct {low(result,w)} {want})")
    return "\n".join(f.lines+[f"(assert (or {' '.join(errors)}))","(check-sat)"])


def verify(compiler, solver):
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp)/"input.ll"
        all_cases = list(cases())
        require(len(all_cases) == 260, "check unary case count")
        # Keep each module below the fixed-entry emitter's 128-function limit.
        for start in range(0,len(all_cases),80):
            group = all_cases[start:start+80]
            path.write_text("".join(fixture(*case) for case in group))
            subprocess.run(["llvm-as",path,"-o","/dev/null"],check=True)
            for mode in ([], ["--opt"]):
                code = subprocess.check_output([compiler,"emit",path,*mode],text=True)
                check_source(code, group)
                if start:
                    continue
                for old,new in [("leading_zeros", "trailing_zeros"), ("min(13)", "min(12)"),
                                ("fuel < 2", "fuel < 1")]:
                    try:
                        check_source(code.replace(old,new), group)
                    except ValueError:
                        continue
                    raise ValueError(f"missed mutation of {old}")
    # For native widths the operand already has precisely its LLVM width.
    widths = [w for w in range(1,65) if w not in (8,16,32,64)]
    text = "\n".join(query(w)+"\n(reset)" for w in widths)
    results = subprocess.check_output([solver,"-in"],input=text,text=True,timeout=240)
    require(results.split() == ["unsat"]*len(widths), results)
    print("520 emitted unary entries matched, padding checked at 60 non-native widths")


if __name__ == "__main__":
    verify(*sys.argv[1:])
