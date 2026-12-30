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
        harness = re.compile(r"Checking harness (?:\w+::)*(\w+)\.\.\.")
        summary = re.compile(r"Complete - (\d+) successfully verified harnesses, 0 failures, (\d+) total\.")
        lines = log.splitlines()
        actual = Counter(m[1] for line in lines if (m := harness.fullmatch(line)))
        if not expected or actual != expected:
            raise ValueError(f"Missing {expected - actual}, unexpected {actual - expected}")
        # Separate invocations append to the same log. Do not let a summary
        # cover harnesses belonging to a different invocation.
        pending = set()
        for line in lines:
            if match := harness.fullmatch(line):
                # Repeated properties are run on distinct generated programs.
                if match[1] in pending:
                    raise ValueError(f"Kani summaries include a duplicate harness: {match[1]}")
                pending.add(match[1])
            elif "Complete - " in line:
                result = summary.fullmatch(line)
                if (not result or not pending or result[1] != result[2] or
                        int(result[1]) != len(pending)):
                    raise ValueError("Kani summaries do not match the preceding harnesses")
                pending.clear()
        if pending:
            raise ValueError("Kani summaries do not confirm every harness")
        print(f"Verified {len(expected)} harnesses across {sum(expected.values())} executions")
    else:
        raise ValueError("expected verus or kani")


if __name__ == "__main__":
    inventory = Path(__file__).resolve().parents[1] / "docs/proofs.json"
    compare(sys.argv[1], Path(sys.argv[2]).read_text(), json.loads(inventory.read_text())["suites"])
