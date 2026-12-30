"""Check the signed and unsigned high-product arms over all supported widths."""
from pathlib import Path
import re
import subprocess
import sys


def extract(source, op):
    # Parse the two guards independently. Check the input and output masks
    # and the default error as well as the multiplication and its operands.
    text = "".join(source.split())
    for part in [
        "fnmask(w:u32)->u64{u64::MAX.checked_shr(64u32.saturating_sub(w)).unwrap_or(0)}",
        "fnsigned(v:u64,w:u32)->i64{letshift=64-w.clamp(1,64);((v<<shift)asi64)>>shift}",
        "fnbin(op:&str,w:u32,a:u64,b:u64)->Trap<u64>{letm=mask(w);let(a,b)=(a&m,b&m);letv=matchop{",
        '_=>returnErr("invalidbinaryop"),};Ok(v&m)}',
    ]:
        if text.count(part) != 1:
            raise ValueError(f"review high product dependencies: {part}")
    if text.count(f'"{op}"') != 1:
        raise ValueError(f"review {op} dispatch")
    [(start, stop, body)] = re.findall(
        rf'"{op}"if\((\d+)\.\.=(\d+)\)\.contains\(&w\)=>([^"]+)', text)
    if body.startswith("{") and body.endswith("}"):
        body = body[1:-1]
    else:
        body = body.removesuffix(",")
    kind = "i128" if op == "smulh" else "u128"
    factor = kind + r"::from\((signed\([ab],w\)|[ab])\)"
    match = re.fullmatch(r"\(\(" + factor + r"\*" + factor + r"\)>>(w|\d+)\)asu64", body)
    if not match:
        raise ValueError(f"review {op} arithmetic: {body}")
    return int(start), int(stop), *match.groups()


def guard(info):
    first, last = info[:2]
    return f"""(set-logic QF_LIA)
(declare-const w Int)
(assert (<= 0 w 4294967295))
(assert (distinct (<= {first} w {last}) (and (> w 0) (< w 65))))
"""


def bounds(signed):
    # Every narrower signed or unsigned factor lies in the corresponding
    # 64-bit range. Include the i64 minimum times itself.
    lo, hi = (-(1 << 63), (1 << 63)-1) if signed else (0, (1 << 64)-1)
    lower, upper = (-(1 << 127), 1 << 127) if signed else (0, 1 << 128)
    def numeral(n):
        return f"(- {-n})" if n < 0 else str(n)

    return f"""(set-logic QF_NIA)
(declare-const a Int)
(declare-const b Int)
(assert (and (<= {numeral(lo)} a {hi}) (<= {numeral(lo)} b {hi})))
(assert (or (< (* a b) {numeral(lower)}) (>= (* a b) {upper})))
"""


def query(info, signed, w):
    _, _, lhs, rhs, shift = info
    amount = w if shift == "w" else int(shift)
    if not 0 <= amount < 128:
        raise ValueError("invalid wide shift")

    def factor(expr):
        if expr in ("a", "b"):
            return f"((_ zero_extend 64) (bvand {expr} mask))"
        arg = expr[len("signed(")]
        return f"((_ sign_extend 64) (bvashr (bvshl (bvand {arg} mask) k) k))"

    def oracle(arg):
        extend = "sign_extend" if signed else "zero_extend"
        return f"((_ {extend} {128-w}) ((_ extract {w-1} 0) {arg}))"

    # Split at the exact product. Equal factors imply equal products. The
    # projection below is checked even for 128-bit words no pair produces.
    shr = "bvashr" if signed else "bvlshr"
    return f"""(set-logic QF_BV)
(declare-const a (_ BitVec 64))
(declare-const b (_ BitVec 64))
(declare-const p (_ BitVec 128))
(define-fun k () (_ BitVec 64) (_ bv{64-w} 64))
(define-fun mask () (_ BitVec 64) (bvlshr #xffffffffffffffff k))
(define-fun actual () (_ BitVec 64)
  (bvand ((_ extract 63 0) ({shr} p (_ bv{amount} 128))) mask))
(define-fun high () (_ BitVec 64)
  ((_ zero_extend {64-w}) ((_ extract {2*w-1} {w}) p)))
(assert (or (distinct {factor(lhs)} {oracle('a')})
            (distinct {factor(rhs)} {oracle('b')})
            (distinct actual high)))
"""


if __name__ == "__main__":
    source = Path("src/runtime.rs").read_text()
    checks, controls = [], []
    for op in ("umulh", "smulh"):
        signed = op == "smulh"
        info = extract(source, op)
        checks.extend([guard(info), bounds(signed)])
        checks.extend(query(info, signed, w) for w in range(1, 65))
        for altered in ("0..=64", "1..=63"):
            changed = source.replace(f'"{op}" if (1..=64)', f'"{op}" if ({altered})')
            controls.append(guard(extract(changed, op)))
        # A high-bit operand pair witnesses the altered shift in each mode.
        before, arm = source.split(f'"{op}" if')
        bad = before + f'"{op}" if' + arm.replace(">> w)", ">> 63)", 1)
        controls.append(query(extract(bad, op), signed, 64) +
                        f"(assert (= p (_ bv{1<<126} 128)))\n")
    for arg in "ab":
        broken = source.replace(f"i128::from(signed({arg}, w))", f"i128::from({arg})")
        controls.append(query(extract(broken, "smulh"), True, 64) +
                        f"(assert (= {arg} #x8000000000000000))\n")
    script = "".join(q + "(check-sat)\n(reset)\n" for q in checks + controls)
    answers = subprocess.check_output([sys.argv[1], "-in"], input=script, text=True, timeout=120)
    if answers.split() != ["unsat"] * len(checks) + ["sat"] * len(controls):
        raise ValueError(f"review high-product behavior: {answers}")
    print(f"Multiply high: {len(checks)} symbolic checks and {len(controls)} controls passed")
