"""Compare reverse-shift overflow detection with a double-width clamp."""
import subprocess
import sys


def query(w, signed, broken):
    def bv(n, bits=w):
        return f"(_ bv{n % (1 << bits)} {bits})"

    low = -(1 << (w-1)) if signed else 0
    high = (1 << (w-1 if signed else w)) - 1
    rev = "bvashr" if signed else "bvlshr"
    widen = "sign_extend" if signed else "zero_extend"
    lt = "bvslt" if signed else "bvult"
    limit = f"(ite (bvslt x {bv(0)}) {bv(low)} {bv(high)})" if signed else bv(high)
    if broken:
        limit = bv(0)
    return f"""
(reset)
(set-logic QF_BV)
(declare-const x (_ BitVec {w}))
(declare-const k (_ BitVec {w}))
(assert (bvult k {bv(w)}))
(define-fun y () (_ BitVec {w}) (bvshl x k))
(define-fun result () (_ BitVec {w}) (ite (= x ({rev} y k)) y {limit}))
(define-fun wide () (_ BitVec {2*w}) (bvshl ((_ {widen} {w}) x) ((_ zero_extend {w}) k)))
(define-fun oracle () (_ BitVec {w})
 (ite ({lt} wide {bv(low,2*w)}) {bv(low)}
 (ite ({lt} {bv(high,2*w)} wide) {bv(high)} ((_ extract {w-1} 0) wide))))
(assert (distinct oracle result))
(check-sat)
"""


cases = [(w, s, False) for w in range(1, 65) for s in (False, True)]
cases += [(w, s, True) for w in (2, 8, 32, 64) for s in (False, True)]
result = subprocess.run([sys.argv[1], "-in"], text=True, check=True, timeout=600,
                        input="".join(query(*case) for case in cases), stdout=subprocess.PIPE)
for case, answer in zip(cases, result.stdout.splitlines(), strict=True):
    if answer != ("sat" if case[2] else "unsat"):
        raise ValueError((case, answer))
print("Saturating shifts: 128 symbolic checks and 8 negative controls passed")
