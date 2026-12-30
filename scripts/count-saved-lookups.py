"""Compare generated dispatchers with and without checked-location reuse.

With --instrument INPUT, print a block-entry tracing version of INPUT.
With BASE CANDIDATE [TRACE ...], check the source rewrite and report the
location checks avoided per successful trace. No generated code runs here.
"""
from collections import Counter
from pathlib import Path
import re
import sys


CHARGE = re.compile(r"m\.charge\(\d+\)\?;")
READ = re.compile(r"let \(_read,_slot\)=read_for_update::<([1248])>\(m,([^,]+)\)\?; (.+)=_read;")
WRITE = re.compile(r"write_update::<([1248])>\(m,([^,]+),_slot,(.+)\)\?;")


def compare(base, candidate):
    helper = (Path(__file__).resolve().parents[1] / "src/saved_location.rs").read_text()
    if candidate.count(helper) != 1:
        raise ValueError("expected one copy of the saved-location helper")
    # A successful store to this address requires a writable load, so
    # the ordinary and saved reads each locate once. The saved store
    # must have no access, locate, or fallback call of its own.
    store = helper.split("fn write_update", 1)[1]
    if any(op in store for op in (".locate(", ".access(", ".store(")):
        raise ValueError("review saved store")
    for text in [
        "let (slot, range) = m.locate(ptr, N)?;",
        "let (index, range) = self.locate(ptr, n)?;",
        "fn store(&mut self, ptr: u64, width: u32, value: u64) -> Trap<()> {\n"
        "        let bytes = self.access(ptr, width.div_ceil(8) as usize)?;",
    ]:
        if candidate.count(text) != 1:
            raise ValueError(f"review lookup path: {text}")
    restored = candidate.replace(helper, "").splitlines()
    pending = block = None
    sites = Counter()
    charges = set()
    for number, line in enumerate(restored, 1):
        if CHARGE.fullmatch(line):
            block = number
            charges.add(number)
        if match := READ.fullmatch(line):
            n, ptr, dest = match.groups()
            if pending or block is None:
                raise ValueError("unexpected saved load")
            pending = (block, n, ptr)
            restored[number - 1] = f"{dest} = m.load({ptr}, {8 * int(n)})?;"
        elif match := WRITE.fullmatch(line):
            n, ptr, value = match.groups()
            if pending != (block, n, ptr):
                raise ValueError("pointer, width or block mismatch")
            sites[block] += 1
            pending = None
            restored[number - 1] = f"m.store({ptr}, {8 * int(n)}, {value})?;"
    if pending or not sites or restored != base.splitlines():
        raise ValueError("other generated source differences or missing updates")
    return charges, sites


def report(trace, charges, sites):
    counts = Counter()
    for line in Path(trace).read_text().splitlines():
        if re.fullmatch(r"copy \d+ \d+ \d+", line):
            continue
        match = re.fullmatch(r"block (\d+)", line)
        if not match or int(match[1]) not in charges:
            raise ValueError(f"unknown trace event: {line}")
        counts[int(match[1])] += 1
    if not counts:
        raise ValueError("empty trace")
    savings = {line: occurrences * counts[line] for line, occurrences in sites.items() if counts[line]}
    print(f"Executed blocks: {counts.total()}, eliminated store lookups: {sum(savings.values())}")
    for line, n in sorted(savings.items(), key=lambda item: -item[1]):
        print(f"  Dispatcher charge line {line}: {n}")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--instrument":
        for number, line in enumerate(Path(sys.argv[2]).read_text().splitlines(), 1):
            print(line)
            if CHARGE.fullmatch(line):
                print(f'eprintln!("block {number}");')
    elif len(sys.argv) >= 3:
        charges, sites = compare(Path(sys.argv[1]).read_text(), Path(sys.argv[2]).read_text())
        print(f"Matched stores: {sites.total()} across {len(sites)} blocks")
        for trace in sys.argv[3:]:
            report(trace, charges, sites)
    else:
        raise SystemExit(__doc__)
