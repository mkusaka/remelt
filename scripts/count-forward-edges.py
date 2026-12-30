"""Check single-predecessor arm joins and count them on successful split traces."""
from pathlib import Path
import re
import sys

ARM = re.compile(r"\((\d+),(\d+),0\) => \{")
CHARGE = re.compile(r"m\.charge\(\d+\)\?;")


def compare(base, candidate):
    lines = base.splitlines()
    after = iter(candidate.splitlines())
    result, skipped = [], set()
    pos = 0
    previous = None
    for i, line in enumerate(lines):
        if CHARGE.fullmatch(line):
            previous = i + 1
        if line != "}," or i + 2 >= len(lines):
            continue
        arm = ARM.fullmatch(lines[i + 1])
        if not arm or not CHARGE.fullmatch(lines[i + 2]):
            continue
        fn, block = map(int, arm.groups())
        prefix = f"fr.prev = {block - 1}; fr.pc = ({fn},"
        if not lines[i - 1].startswith(prefix):
            continue
        # Confirm the exact removal and rebuild this boundary if joined.
        result.extend(next(after, None) for _ in range(i - pos))
        boundary = next(after, None)
        if boundary == "},":
            result.append(boundary)
            pos = i + 1
            continue
        if block % 32 == 0:
            raise ValueError("crossed a dispatch group")
        branch = lines[i - 1]
        if branch == f"{prefix}{block},0);":
            charge = boundary
        elif branch.startswith(prefix + "if ") and f"{{ {block} }}" in branch:
            if boundary != f"if fr.pc.1 != {block} {{ continue; }}":
                raise ValueError("missing side-exit guard")
            charge = next(after, None)
        else:
            raise ValueError("missing forward target")
        skipped.add((previous, i + 3))
        result.extend([lines[i], lines[i + 1], charge])
        pos = i + 3
    result.extend(after)
    if not skipped or result != lines:
        raise ValueError("missing join or unaccounted source change")
    print(f"Verified {len(skipped)} joined edges")
    return skipped


def report(path, valid, edges):
    previous, skipped = None, 0
    for line in path.read_text().splitlines():
        if re.fullmatch(r"copy \d+ \d+ \d+", line):
            continue
        match = re.fullmatch(r"block (\d+)", line)
        if not match or int(match[1]) not in valid:
            raise ValueError(f"unknown trace event: {line}")
        current = int(match[1])
        skipped += (previous, current) in edges
        previous = current
    if previous is None:
        raise ValueError("empty trace")
    print(f"Skipped inner matches: {skipped}")


if __name__ == "__main__":
    if len(sys.argv) < 3:
        raise SystemExit("count-forward-edges.py BASE CANDIDATE [TRACE ...]")
    source = Path(sys.argv[1]).read_text()
    edges = compare(source, Path(sys.argv[2]).read_text())
    charges = {i for i, line in enumerate(source.splitlines(), 1) if CHARGE.fullmatch(line)}
    for path in sys.argv[3:]:
        report(Path(path), charges, edges)
