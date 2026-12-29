"""Compare the executable fcmp truth table with IEEE sign/exponent/field order."""
from pathlib import Path
import re
import subprocess
import sys
import tempfile

# LLVM predicate encoding, least significant bit first in the truth mask.
# Equality, greater, less, unordered are mutually exclusive.
PREDICATES = ("false oeq ogt oge olt ole one ord uno ueq ugt uge ult ule une true").split()


def table(source):
    body = source.split("fn float_cmp(",1)[1].split("\n}",1)[0]
    if "let unordered = a.is_nan() || b.is_nan();" not in body:
        raise ValueError("unrecognized unordered test")
    entries = re.findall(r'^        "(\w+)" => (.+),$',body,re.M)
    if len(entries) != 16 or set(dict(entries)) != set(PREDICATES):
        raise ValueError("incomplete fcmp implementation")
    return dict(entries)


def lower(expr):
    if expr in ("false","true","unordered"):
        return expr
    if expr == "!unordered":
        return "(not unordered)"
    for split, op in ((" || ","or"),(" && ","and")):
        if split in expr:
            a,b = expr.split(split)
            return f"({op} {lower(a)} {lower(b)})"
    op = {"a == b":"eq","a != b":"ne","a < b":"lt","a <= b":"leq",
          "a > b":"gt","a >= b":"geq"}[expr]
    return "(not (fp.eq a b))" if op == "ne" else f"(fp.{op} a b)"


def obligation(width, predicates):
    exponent, precision = {32:(8,24),64:(11,53)}[width]
    sign = 1 << (width-1)
    infinity = sign - (1 << (precision-1))
    def word(n):
        return f"(_ bv{n} {width})"

    def promote(bits):
        f = f"((_ to_fp {exponent} {precision}) {bits})"
        return f"((_ to_fp 11 53) RNE {f})" if width == 32 else f

    checks=[]
    for mask,name in enumerate(PREDICATES):
        reference = f"(not (= (bvand state (_ bv{mask} 4)) #x0))"
        checks.append(f"(distinct {reference} {lower(predicates[name])})")
    return f"""
(set-logic QF_FPBV)
(set-option :timeout 60000)
(declare-const x (_ BitVec {width}))
(declare-const y (_ BitVec {width}))
(define-fun a () Float64 {promote('x')})
(define-fun b () Float64 {promote('y')})
(define-fun unordered () Bool (or (fp.isNaN a) (fp.isNaN b)))
(define-fun mx () (_ BitVec {width}) (bvand x {word(sign-1)}))
(define-fun my () (_ BitVec {width}) (bvand y {word(sign-1)}))
(define-fun nan () Bool (or (bvugt mx {word(infinity)}) (bvugt my {word(infinity)})))
(define-fun equal () Bool (or (= x y) (= (bvor mx my) {word(0)})))
(define-fun less () Bool (ite (bvuge x {word(sign)})
    (or (bvult y {word(sign)}) (bvugt mx my))
    (and (bvult y {word(sign)}) (bvult mx my))))
(define-fun state () (_ BitVec 4) (ite nan #x8 (ite equal #x1 (ite less #x4 #x2))))
(assert (or {' '.join(checks)}))
(check-sat)
"""


def verify(compiler, z3):
    runtime = Path("src/runtime.rs").read_text()
    predicates = table(runtime)
    for w, ty in ((32,"float"),(64,"double")):
        ir = "".join(f"define i1 @p{i}({ty} %a, {ty} %b) {{\n"
                     f"%r = fcmp {name} {ty} %a, %b\nret i1 %r\n}}\n"
                     for i,name in enumerate(PREDICATES))
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "predicates.ll"
            path.write_text(ir)
            subprocess.run(["llvm-as",path,"-o","/dev/null"],check=True)
            for flags in ([],["--opt"]):
                src = subprocess.check_output([compiler,"emit",path,*flags],text=True)
                if table(src) != predicates:
                    raise ValueError("emitted predicate table drift")
                for i,name in enumerate(PREDICATES):
                    body = src.split(f"pub fn entry_{i}(",1)[1].split("\n}",1)[0]
                    if f'r[2]=cmp("f{name}",{w},r[0],r[1])?;' not in body:
                        raise ValueError(f"wrong routing for fcmp {name}")
        result = subprocess.check_output([z3,"-in"],input=obligation(w,predicates),
                                         text=True,timeout=100)
        if result.strip() != "unsat":
            raise ValueError(f"fcmp {ty}: {result}")
        print(f"fcmp {ty}: 16 predicates verified")


if __name__ == "__main__":
    verify(*sys.argv[1:])
