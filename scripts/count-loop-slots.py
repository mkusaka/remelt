"""Check a loop-register rewrite and count frame assignments in successful traces."""
from collections import Counter
from pathlib import Path
import re
import sys


CHARGE = re.compile(r"m\.charge\(\d+\)\?;")
ARM = re.compile(
    r"^(\(\d+,\d+\|\d+,0\) => )\{\n((?:let mut _l.*\n)+)"
    r"(loop \{ if fr\.pc\.1 == [\s\S]*?\n)\}\n((?:r\[\d+\]=_l\d+;\n)+)\},\n",
    re.MULTILINE,
)


def compare(base, candidate):
    # Index by the exact dispatch key. Line numbers in traces refer to
    # the uninstrumented baseline, including its prelude.
    where = {line.split("loop {")[0]: n for n, line in enumerate(base.splitlines(), 1)
             if ") => loop { if fr.pc.1 ==" in line}
    blocks = {}

    def restore(match):
        key, entry, loop, exit_code = match.groups()
        slots = re.findall(r"let mut _l(\d+)=r\[\1\];", entry)
        if (not slots or len(set(slots)) != len(slots)
                or entry != "".join(f"let mut _l{i}=r[{i}];\n" for i in slots)
                or exit_code != "".join(f"r[{i}]=_l{i};\n" for i in slots)
                or any(f"r[{i}]" in loop for i in slots)
                or set(re.findall(r"_l(\d+)", loop)) != set(slots)):
            raise ValueError(f"wrong snapshot or writeback in {key}")
        original = key + re.sub(r"_l(\d+)", r"r[\1]", loop) + "},\n"
        for line_num, line in enumerate(original.splitlines(), where[key]):
            if CHARGE.fullmatch(line):
                charge = line_num
                blocks[charge] = (key, len(slots), 0)
            elif assignment := re.match(r"^(r\[\d+\]|\((?:r\[\d+\],)+\))\s*=", line):
                names = re.findall(r"r\[(\d+)\]", assignment[1])
                if any(i not in slots for i in names):
                    raise ValueError(f"unexpected destination in {key}")
                blocks[charge] = (key, len(slots), blocks[charge][2] + len(names))
        return original

    restored, n = ARM.subn(restore, candidate)
    if not n or len(blocks) != 2*n or restored != base:
        raise ValueError("missing pair or unaccounted source change")
    print(f"Verified {n} paired arms")
    return blocks


def report(path, blocks, valid):
    old, new = Counter(), Counter()
    previous = None
    for line in Path(path).read_text().splitlines():
        if re.fullmatch(r"copy \d+ \d+ \d+", line):
            continue
        match = re.fullmatch(r"block (\d+)", line)
        if not match or int(match[1]) not in valid:
            raise ValueError(f"unknown trace event: {line}")
        current, slots, writes = blocks.get(int(match[1]), (None, 0, 0))
        if current:
            old[current] += writes
            if current != previous:
                new[current] += slots
        previous = current
    print(f"Frame assignments in selected loops: {old.total()} to {new.total()}")
    for key in old:
        print(f"{key} {old[key]} to {new[key]}")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--instrument":
        for i, line in enumerate(Path(sys.argv[2]).read_text().splitlines(), 1):
            print(line)
            if CHARGE.fullmatch(line):
                print(f'eprintln!("block {i}");')
    elif len(sys.argv) >= 3:
        source = Path(sys.argv[1]).read_text()
        rewrites = compare(source, Path(sys.argv[2]).read_text())
        charges = {i for i, line in enumerate(source.splitlines(), 1) if CHARGE.fullmatch(line)}
        for trace in sys.argv[3:]:
            report(trace, rewrites, charges)
    else:
        raise SystemExit("count-loop-slots.py --instrument BASE | BASE CANDIDATE [TRACE ...]")
