"""Check that the proof pipeline rejects wrong semantics and malformed certificates."""
from dataclasses import replace
import subprocess
import sys
from pathlib import Path

import conversions
import float as floats
import roundtrip
import scalar


def rejects(f, *args):
    try:
        f(*args)
    except ValueError:
        return
    raise AssertionError(f"mutation accepted by {f.__name__}")


def main(z3):
    rule = next(scalar.rules(8))
    scalar.prove(z3, [[rule]])
    broken = replace(rule, rust=rule.rust.replace("bvadd","bvsub"))
    # Require an actual counterexample rather than treating timeout as success.
    try:
        scalar.prove(z3, [[broken]])
    except ValueError as exc:
        if not str(exc).endswith(": sat"):
            raise
    else:
        raise AssertionError("accepted subtraction for addition")
    route = (f'"{rule.name}" => entry_0(args.try_into().map_err(|_| "argument count")?,'
             'fuel).map_err(String::from),')
    source = rule.entry(0) + route
    scalar.validate_output([rule], source)
    rejects(scalar.validate_output, [rule], source.replace("wrapping_add", "wrapping_sub"))
    rejects(scalar.validate_output, [rule], source.replace("=> entry_0", "=> entry_1"))

    predicates = floats.table(Path("src/runtime.rs").read_text())
    fp = floats.obligation(32, predicates)
    wrong_fp = floats.obligation(32, {**predicates, "oeq": "a != b"})
    bounds = conversions.query(64)
    wrong_bounds = bounds.replace("(fp.lt n ", "(fp.leq n ")
    for good, bad in ((fp, wrong_fp), (bounds, wrong_bounds)):
        for query, expected_result in ((good, "unsat"), (bad, "sat")):
            answer = subprocess.check_output(
                [z3, "-in"], input=query, text=True, timeout=210
            ).strip()
            if answer != expected_result:
                raise AssertionError(f"expected {expected_result}, got {answer}")
    header = "; probes::probe_add\ndefine double @add(double %a, double %b) {\nstart:\n"
    ir = header + " %r = fadd double %a, %b\n ret double %r\n}\n"
    expected = {"add":("double","double","ab","fadd double %a, %b")}
    roundtrip.check(ir, expected)
    rejects(roundtrip.check,ir.replace("fadd","fadd fast"),expected)
    rejects(roundtrip.check,ir.replace("ret double %r","ret double %b"),expected)
    print("Proof positive and negative controls passed")


if __name__ == "__main__":
    main(*sys.argv[1:])
