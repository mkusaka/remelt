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


def query(w):
    exp, frac = {32:(8,23),64:(11,52)}[w]
    def word(n):
        return f"(_ bv{n} {w})"
    def cutoff(n):
        return word(threshold(n,frac,exp))
    def double(n):
        # All limit values are exact positive powers of two.
        return f"((_ to_fp_unsigned 11 53) RNE (_ bv{n} 128))"

    tests = []
    for out in range(1,65):
        for signed in (False,True):
            limit = 1 << (out - int(signed))
            # Positive values must be below max+1, negative absolute values
            # below |min|+1. Infinities and all NaNs have larger magnitudes.
            boundary = f"(ite negative {cutoff(limit+1 if signed else 1)} {cutoff(limit)})"
            expected = f"(bvult magnitude {boundary})"
            lower = f"(fp.neg {double(limit)})" if signed else "(_ +zero 11 53)"
            rust = f"(and (fp.leq {lower} n) (fp.lt n {double(limit)}))"
            tests.append(f"(distinct {rust} {expected})")
    return f"""
(set-logic QF_FPBV)
(set-option :timeout 180000)
(declare-const x (_ BitVec {w}))
(define-fun negative () Bool (= ((_ extract {w-1} {w-1}) x) #b1))
(define-fun magnitude () (_ BitVec {w}) (bvand x {word((1<<(w-1))-1)}))
(define-fun widened () Float64 ((_ to_fp 11 53) RNE ((_ to_fp {exp} {frac+1}) x)))
(define-fun n () Float64 (fp.roundToIntegral RTZ widened))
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
    for width in (32,64):
        result = subprocess.check_output([z3,"-in"],input=query(width),
                                         text=True,timeout=210)
        if result.strip() != "unsat":
            raise ValueError(f"conversion from f{width}: {result}")
        print(f"f{width}: 128 conversion domains verified")


if __name__ == "__main__":
    verify(*sys.argv[1:])
