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


def emitted_table(source, width):
    # Require the whole scalar block, including operand order, precision,
    # argument masking, the two-instruction charge and the i1 return.
    cast = " as u32" if width == 32 else ""
    prefix = (
        'args:&[u64;2], fuel:u64)->Result<u64,&\'static str>{\n'
        'if fuel < 2 { return Err("out of fuel"); }\n'
        'let mut r = [0u64; 3];\n'
        f'r[0] = args[0] & mask({width});\n'
        f'r[1] = args[1] & mask({width});\n'
        f'r[2] = {{let x=f{width}::from_bits(r[0]{cast});'
        f'let y=f{width}::from_bits(r[1]{cast});u64::from('
    )
    suffix = ")};\nreturn Ok(r[2] & mask(1));"
    predicates = {}
    for i, name in enumerate(PREDICATES):
        body = source.split(f"pub fn entry_{i}(", 1)[1].split("\n}", 1)[0]
        if not body.startswith(prefix) or not body.endswith(suffix):
            raise ValueError(f"wrong routing for fcmp {name}")
        predicates[name] = body[len(prefix):-len(suffix)]
    return predicates


def inline_expr(expr):
    # Only the grammar of the emitted comparison expressions is accepted.
    for split, op in ((" || ", "or"), (" && ", "and")):
        if split in expr:
            return f"({op} " + " ".join(map(inline_expr, expr.split(split))) + ")"
    if expr in ("false", "true"):
        return expr
    if expr.startswith("!(") and expr.endswith(")"):
        return f"(not {inline_expr(expr[2:-1])})"
    for var, arg in (("x", "a"), ("y", "b")):
        if expr == f"{var}.is_nan()":
            return f"(fp.isNaN {arg})"
        if expr == f"!{var}.is_nan()":
            return f"(not (fp.isNaN {arg}))"
    if not re.fullmatch(r"x (==|!=|<|<=|>|>=) y", expr):
        raise ValueError(f"unrecognized fcmp expression: {expr}")
    return lower("a" + expr[1:-1] + "b")


def obligation(width, predicates, *, emitted=False):
    exponent, precision = {32:(8,24),64:(11,53)}[width]
    sign = 1 << (width-1)
    infinity = sign - (1 << (precision-1))
    def word(n):
        return f"(_ bv{n} {width})"

    precision_type = f"Float{width}" if emitted else "Float64"
    encode = inline_expr if emitted else lower

    def promote(bits):
        f = f"((_ to_fp {exponent} {precision}) {bits})"
        return f"((_ to_fp 11 53) RNE {f})" if width == 32 and not emitted else f

    checks=[]
    for mask,name in enumerate(PREDICATES):
        reference = f"(not (= (bvand state (_ bv{mask} 4)) #x0))"
        checks.append(f"(distinct {reference} {encode(predicates[name])})")
    return f"""
(set-logic QF_FPBV)
(set-option :timeout 60000)
(declare-const x (_ BitVec {width}))
(declare-const y (_ BitVec {width}))
(define-fun a () {precision_type} {promote('x')})
(define-fun b () {precision_type} {promote('y')})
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
                generated = emitted_table(src, w)
                result = subprocess.check_output(
                    [z3, "-in"], input=obligation(w, generated, emitted=True),
                    text=True, timeout=100,
                )
                if result.strip() != "unsat":
                    raise ValueError(f"emitted fcmp {ty} {flags}: {result}")
        result = subprocess.check_output([z3,"-in"],input=obligation(w,predicates),
                                         text=True,timeout=100)
        if result.strip() != "unsat":
            raise ValueError(f"fcmp {ty}: {result}")
        print(f"fcmp {ty}: 16 predicates verified")


if __name__ == "__main__":
    verify(*sys.argv[1:])
