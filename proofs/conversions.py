"""Compare float-to-integer acceptance with exact bit-pattern cutoffs."""
from pathlib import Path
import subprocess
import sys


def threshold(n, frac, exp):
    # Least positive floating representation >= the positive integer n.
    highest = n.bit_length() - 1
    power = highest - frac
    if power <= 0:
        significand = n << -power
    else:
        significand = (n + (1 << power) - 1) >> power
    bias = (1 << (exp - 1)) - 1
    return ((highest + bias - 1) << frac) + significand


def query(w, vector=False):
    exp, frac = {32:(8,23),64:(11,52)}[w]
    def word(n):
        return f"(_ bv{n} {w})"
    def cutoff(n):
        return word(threshold(n,frac,exp))
    def double(n):
        # All limit values are exact positive powers of two.
        return f"((_ to_fp_unsigned {e} {p}) RNE (_ bv{n} 128))"

    e, p = (exp, frac+1) if vector else (11, 53)
    source = f"((_ to_fp {exp} {frac+1}) x)"
    if not vector:
        source = f"((_ to_fp 11 53) RNE {source})"

    tests = []
    for out in range(1,65):
        for signed in (False,True):
            limit = 1 << (out - int(signed))
            # Positive values must be below max+1, negative absolute values
            # below |min|+1. Infinities and all NaNs have larger magnitudes.
            boundary = f"(ite negative {cutoff(limit+1 if signed else 1)} {cutoff(limit)})"
            expected = f"(bvult magnitude {boundary})"
            lower = f"(fp.neg {double(limit)})" if signed else f"(_ +zero {e} {p})"
            rust = f"(and (fp.leq {lower} n) (fp.lt n {double(limit)}))"
            tests.append(f"(distinct {rust} {expected})")
    return f"""
(set-logic QF_FPBV)
(set-option :timeout 180000)
(declare-const x (_ BitVec {w}))
(define-fun negative () Bool (= ((_ extract {w-1} {w-1}) x) #b1))
(define-fun magnitude () (_ BitVec {w}) (bvand x {word((1<<(w-1))-1)}))
(define-fun n () (_ FloatingPoint {e} {p}) (fp.roundToIntegral RTZ {source}))
(assert (or {' '.join(tests)}))
(check-sat)
"""


def verify(z3):
    runtime = Path("src/runtime.rs").read_text()
    for code in [
        'let n = float_value(a, w)?.trunc();',
        'let is_signed = op == "fptosi";',
        'let limit = (1u128 << (out - u32::from(is_signed))) as f64;',
        'let lower = if is_signed { -limit } else { 0.0 };',
        'if !(lower..limit).contains(&n) {',
        'return Err("out of range float to integer");',
    ]:
        if runtime.count(code) != 1:
            raise ValueError("float range check changed, review proof")
    vector = Path("src/vector.rs").read_text().split("fn float_to_integer_lane(",1)[1].split("Ok(Reg(result))",1)[0]
    steps = [
        'let signed = op == "fptosi";',
        'let limit = (1u128 << (out - u32::from(signed))) as f64;',
        'let low = bits(if signed { -limit } else { 0.0 });',
        'Inst::Unary(truncated, "trunc".into(), w, value),',
        'Inst::Cmp(above, "foge".into(), w, Reg(truncated), low),',
        'Inst::Cmp(below, "folt".into(), w, Reg(truncated), bits(limit)),',
        'Inst::Bin(valid, "and".into(), 1, Reg(above), Reg(below)),',
        'Inst::Select(masked, Reg(valid), value, Imm(0)),',
        'Inst::Freeze(safe, Reg(masked)),',
        'Inst::Cast(payload, op.into(), w, Reg(safe), out),',
        'Inst::Select(result, Reg(valid), Reg(payload), Poison),',
    ]
    for line in steps:
        if vector.count(line) != 1:
            raise ValueError(f"review lane validity check: {line}")
        vector = vector.split(line,1)[1]
    # The f64 lane and f64 scalar predicates have identical precision.
    for width, lane in ((32,True),(32,False),(64,False)):
        result = subprocess.check_output([z3,"-in"],input=query(width,lane),
                                         text=True,timeout=210)
        if result.strip() != "unsat":
            raise ValueError(f"conversion from f{width}: {result}")
        print(f"f{width} (lane precision={lane}): 128 conversion domains verified")


if __name__ == "__main__":
    verify(*sys.argv[1:])
