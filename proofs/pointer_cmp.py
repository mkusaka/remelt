"""Check guest comparison guards and results against allocation/offset pairs."""
from pathlib import Path
import re
import subprocess
import sys


def query(runtime):
    start = "pub(crate) fn cmp("
    if runtime.count(start) != 1:
        raise ValueError("review pointer comparison entry")
    body = runtime.split(start)[1].split("\n}", 1)[0]
    prefix = """op: &str, w: u32, a: u64, b: u64) -> Trap<u64> {
    if let Some(predicate) = op.strip_prefix('p') {
        if w != 64 {
            return Err("invalid pointer width");
        }
        return match predicate {
"""
    suffix = """            _ => Err("unsupported guest pointer ordering"),
        };
    }
    numeric_cmp(op, w, a, b)"""
    if not body.startswith(prefix) or not body.endswith(suffix):
        raise ValueError("review pointer comparison guards")
    expected = {"eq": "=", "ne": "distinct", "ult": "bvult", "ule": "bvule",
                "ugt": "bvugt", "uge": "bvuge"}
    operators = {"==": "=", "!=": "distinct", "<": "bvult", "<=": "bvule",
                 ">": "bvugt", ">=": "bvuge"}
    tests = []
    for line in body[len(prefix):-len(suffix)].splitlines():
        arm = re.fullmatch(
            r'            "(\w+)"( if a >> 32 == b >> 32)? => Ok\(u64::from\(a ([=!<>]=?) b\)\),',
            line,
        )
        if not arm:
            raise ValueError(f"review pointer arm: {line}")
        name, guarded, symbol = arm.groups()
        actual = f"({operators[symbol]} a b)"
        spec = expected.pop(name)
        guard = "same_tag" if guarded else "true"
        if name in ("eq", "ne"):
            reference = f"({spec} a b)"
            valid = "true"
        else:
            reference = f"({spec} ((_ extract 31 0) a) ((_ extract 31 0) b))"
            valid = "(= ((_ extract 63 32) a) ((_ extract 63 32) b))"
        tests.append(f"(distinct {guard} {valid})")
        tests.append(f"(and {valid} (distinct {actual} {reference}))")
    if expected:
        raise ValueError(f"missing pointer arms: {expected}")
    return f"""
(set-logic QF_BV)
(declare-const a (_ BitVec 64))
(declare-const b (_ BitVec 64))
(define-fun same_tag () Bool (= (bvlshr a (_ bv32 64)) (bvlshr b (_ bv32 64))))
(assert (or {' '.join(tests)}))
(check-sat)
"""


if __name__ == "__main__":
    source = Path("src/runtime.rs").read_text()
    result = subprocess.check_output([sys.argv[1], "-in"], input=query(source),
                                     text=True, timeout=30)
    if result.strip() != "unsat":
        raise ValueError(f"pointer comparison mismatch: {result}")
    print("Six guest pointer predicates verified for all pairs of 64-bit tokens")
