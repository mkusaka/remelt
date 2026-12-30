"""Require the complete expected proof set, in addition to successful exit codes."""
from collections import Counter
import json
from pathlib import Path
import re
import sys


def compare(tool, log, suites):
    if tool == "verus":
        expected = {Path(s["source"]).stem: s["verified_obligations"] for s in suites
                    if s["tool"].startswith("Verus")}
        sections = re.split(r"^Verifying (\w+)\.rs$", log, flags=re.M)
        units = sections[1::2]
        if not expected or Counter(units) != Counter(expected.keys()):
            raise ValueError(f"Verus units differ from the inventory: {units}")
        if "verification results::" in sections[0]:
            raise ValueError("Review the verification count before the first unit")
        for unit, section in zip(units, sections[2::2]):
            results = re.findall(r"^verification results:: (\d+) verified, 0 errors$", section, re.M)
            if (section.count("verification results::") != 1 or
                    results != [str(expected[unit])] or not expected[unit]):
                raise ValueError(f"Review the verification count for {unit}: {results}")
        print(f"Verified {sum(expected.values())} obligations in {len(units)} units")
    elif tool == "kani":
        expected = Counter(p["name"] for s in suites if s["tool"].startswith("Kani")
                           for p in s["properties"] for _ in range(p.get("runs", 1)))
        actual = Counter(re.findall(r"Checking harness (?:\w+::)*(\w+)\.\.\.", log))
        if not expected or actual != expected:
            raise ValueError(f"Missing {expected - actual}, unexpected {actual - expected}")
        totals = re.findall(r"Complete - (\d+) successfully verified harnesses, 0 failures, (\d+) total\.", log)
        if (log.count("Complete - ") != len(totals) or
                any(n != t or int(t) == 0 for n, t in totals) or
                sum(int(t) for _, t in totals) != sum(expected.values())):
            raise ValueError("Kani summaries do not confirm every harness")
        print(f"Verified {len(expected)} harnesses across {sum(expected.values())} executions")
    else:
        raise ValueError("expected verus or kani")


if __name__ == "__main__":
    inventory = Path(__file__).resolve().parents[1] / "docs/proofs.json"
    compare(sys.argv[1], Path(sys.argv[2]).read_text(), json.loads(inventory.read_text())["suites"])
