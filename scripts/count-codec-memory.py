"""Count source operations on successful traces from count-loop-slots.py.

Applies to the split LZ4 dispatcher with no guest call continuations
inside the charged instruction sequences. Excludes helper internals.
"""
from collections import Counter
from pathlib import Path
import re
import sys

CHARGE = re.compile(r"m\.charge\(\d+\)\?;")
LOAD = re.compile(r".+ = m.load\([^,]+, (\d+)\)\?;")
STORE = re.compile(r"m.store\([^,]+, (\d+), .+\)\?;")
SITES = {
    "gep": " = gep(",
    "pointer comparison": '=cmp("p',
    "loop load": "loop_load::<",
    "saved load": "read_for_update::<",
    "saved store": "write_update::<",
}


def blocks(source):
    events = {}
    current = None
    for number, line in enumerate(source.splitlines(), 1):
        if CHARGE.fullmatch(line):
            current = events[number] = Counter()
        elif current is not None:
            if line.startswith("fn ") or line.startswith("#[inline"):
                current = None
            elif load := LOAD.fullmatch(line):
                current["load " + load[1]] += 1
            elif store := STORE.fullmatch(line):
                current["store " + store[1]] += 1
            elif line.startswith("m.copy("):
                current["copy"] += 1
            else:
                for label, pattern in SITES.items():
                    if pattern in line:
                        current[label] += 1
    return events


def count(events, trace):
    visits = Counter()
    for line in trace.splitlines():
        if re.fullmatch(r"copy \d+ \d+ \d+", line):
            continue
        match = re.fullmatch(r"block (\d+)", line)
        if not match or int(match[1]) not in events:
            raise ValueError(f"unknown block event: {line}")
        visits[int(match[1])] += 1
    if not visits:
        raise ValueError("empty trace")
    total = Counter()
    for line, times in visits.items():
        for op, n in events[line].items():
            total[op] += times * n
    print(sum(visits.values()), "charged blocks")
    for op in sorted(total):
        print(op, total[op])


if __name__ == "__main__":
    if len(sys.argv) < 3:
        sys.exit("usage: count-codec-memory.py SOURCE TRACE [TRACE ...]")
    events = blocks(Path(sys.argv[1]).read_text())
    for path in sys.argv[2:]:
        count(events, Path(path).read_text())
