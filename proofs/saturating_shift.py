"""Compare reverse-shift overflow detection with a double-width clamp."""
from pathlib import Path
import re
import subprocess
import sys


def extract(source):
    code = "".join(source.split())
    vector = "".join(Path("src/vector.rs").read_text().split())
    if (code.count('"sshl.sat"|"ushl.sat"=>self.sat_shift(dst,w,kind=="sshl.sat",a,b),') != 1
            or vector.count('Noneifmatches!(kind,"sshl.sat"|"ushl.sat")=>{'
                            'self.sat_shift(tmp,w,kind=="sshl.sat",x,y)?}') != 1):
        raise ValueError("review scalar and vector saturation dispatch")
    template = """
        fn sat_shift(&mut self, dst: usize, w: u32, signed: bool, a: Val, k: Val,) -> Parsed<Inst> {
            let shifted = self.binary_temp("LEFT", w, a, k)?;
            let restored = self.binary_temp(if signed { "SIGNED" } else { "UNSIGNED" }, w, shifted, k)?;
            let fits = self.scalar_temp(|r| Inst::Cmp(r, "FITS".into(), w, a, restored))?;
            let limit = if signed {
                let negative = self.scalar_temp(|r| Inst::Cmp(r, "NEG".into(), w, a, Val::Imm(0)))?;
                let min = 1u64 << (w - 1);
                self.scalar_temp(|r| Inst::Select(r, negative, Val::Imm(min), Val::Imm(min - GAP)))?
            } else {
                Val::Imm(u64::MAX >> (64 - w))
            };
            Ok(Inst::Select(dst, fits, shifted, limit))
        }"""
    pattern = re.escape("".join(template.split()))
    for name in ("LEFT", "SIGNED", "UNSIGNED", "FITS", "NEG"):
        # Quoted placeholders distinguish SIGNED from UNSIGNED.
        pattern = pattern.replace(f'"{name}"', '"([a-z]+)"')
    row, = re.findall(pattern.replace("GAP", "([01])"), code)
    return row


def query(w, signed, broken, row):
    left, arithmetic, logical, fits, neg, gap = row
    shift = {"shl": "bvshl", "ashr": "bvashr", "lshr": "bvlshr"}
    same = {"eq": "=", "ne": "distinct"}[fits]
    negative = {"slt": "bvslt", "sgt": "bvsgt", "ult": "bvult"}[neg]

    def bv(n, bits=w):
        return f"(_ bv{n % (1 << bits)} {bits})"

    low = -(1 << (w-1)) if signed else 0
    high = (1 << (w-1 if signed else w)) - 1
    rev = shift[arithmetic if signed else logical]
    widen = "sign_extend" if signed else "zero_extend"
    lt = "bvslt" if signed else "bvult"
    minimum = 1 << (w-1)
    limit = (f"(ite ({negative} x {bv(0)}) {bv(minimum)} {bv(minimum-int(gap))})"
             if signed else bv(((1 << 64)-1) >> (64-w)))
    if broken:
        limit = bv(0)
    return f"""
(reset)
(set-logic QF_BV)
(declare-const x (_ BitVec {w}))
(declare-const k (_ BitVec {w}))
(assert (bvult k {bv(w)}))
(define-fun y () (_ BitVec {w}) ({shift[left]} x k))
(define-fun result () (_ BitVec {w}) (ite ({same} x ({rev} y k)) y {limit}))
(define-fun wide () (_ BitVec {2*w}) (bvshl ((_ {widen} {w}) x) ((_ zero_extend {w}) k)))
(define-fun oracle () (_ BitVec {w})
 (ite ({lt} wide {bv(low,2*w)}) {bv(low)}
 (ite ({lt} {bv(high,2*w)} wide) {bv(high)} ((_ extract {w-1} 0) wide))))
(assert (distinct oracle result))
(check-sat)
"""


source = Path("src/intrinsics.rs").read_text()
row = extract(source)
cases = [(w, s, False, row) for w in range(1, 65) for s in (False, True)]
cases += [(w, s, True, row) for w in (2, 8, 32, 64) for s in (False, True)]
for signed, old, new in [
    (False, '"shl"', '"lshr"'),
    (True, '"ashr"', '"lshr"'),
    (False, '"lshr"', '"ashr"'),
    (False, '"eq"', '"ne"'),
    (True, '"slt"', '"ult"'),
    (True, 'min - 1', 'min - 0'),
]:
    cases.append((8, signed, False, extract(source.replace(old, new))))
result = subprocess.run([sys.argv[1], "-in"], text=True, check=True, timeout=600,
                        input="".join(query(*case) for case in cases), stdout=subprocess.PIPE)
for index, (case, answer) in enumerate(zip(cases, result.stdout.splitlines(), strict=True)):
    if answer != ("sat" if index >= 128 else "unsat"):
        raise ValueError((case, answer))
print("Saturating shifts: 128 symbolic checks and 14 negative controls passed")
