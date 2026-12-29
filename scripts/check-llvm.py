"""Check the pinned LLVM inventory, then report upstream changes without modifying it."""

import argparse
import hashlib
import subprocess
from pathlib import Path
import re
from urllib.request import urlopen

BASE = "llvmorg-19.1.7"
DIGEST = "dc3a6d98f7af51318a97c6dcbbd2e3afe05f78c6008e737cfe29d481cb8f35a3"
DEFS = "llvm/include/llvm/IR/Instruction.def"
VERSION = "cmake/Modules/LLVMVersion.cmake"
DOC = Path(__file__).resolve().parents[1] / "docs" / "coverage.md"
REPO = "llvm/llvm-project"


def download(url):
    with urlopen(url, timeout=30) as response:
        data = response.read(1_048_577)
    if len(data) > 1_048_576:
        raise ValueError("oversized upstream response")
    return data


def definitions(data):
    result = {}
    for line in data.decode().splitlines():
        if not line.lstrip().startswith("HANDLE_"):
            continue
        match = re.match(r"\s*HANDLE_(\w+)_INST\s*\(\s*(\d+),\s*(\w+)\s*,", line)
        if not match:
            raise ValueError("unrecognized instruction macro format")
        family, index, name = match.groups()
        if family == "USER":
            continue
        if int(index) in result:
            raise ValueError("duplicate instruction ID")
        result[int(index)] = (name, family.lower())
    if not result or len({v[0] for v in result.values()}) != len(result):
        raise ValueError("missing or duplicate instruction names")
    return result


def check_inventory(base, markdown):
    spellings = {"VAArg": "va_arg", "AtomicCmpXchg": "cmpxchg"}
    expected = {
        i: (spellings.get(name, name.lower()), family)
        for i, (name, family) in base.items()
    }
    actual = {}
    for line in markdown.splitlines():
        if not re.match(r"^\| \d+", line):
            continue
        match = re.fullmatch(r"\| (\d+) \| `(\w+)` \| (subset|reject) \| (\w+) \|", line)
        if not match:
            raise ValueError("malformed inventory row")
        index, opcode, _, family = match.groups()
        if int(index) in actual:
            raise ValueError("duplicate inventory ID")
        actual[int(index)] = (opcode, family)
    if expected != actual:
        changed = [i for i in sorted(expected.keys() | actual.keys()) if expected.get(i) != actual.get(i)]
        raise ValueError(f"inventory differs from {BASE} at IDs {changed}")
    print(f"{BASE}: {len(actual)} documented opcode names, IDs and families match")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--snapshot", type=Path, help="read local inputs without network access")
    root = parser.parse_args().snapshot

    def read(ref, path):
        if root:
            return (root / ref / Path(path).name).read_bytes()
        return download(f"https://raw.githubusercontent.com/{REPO}/{ref}/{path}")

    pinned = read(BASE, DEFS)
    if hashlib.sha256(pinned).hexdigest() != DIGEST:
        raise ValueError("unexpected pinned Instruction.def digest")
    base = definitions(pinned)
    check_inventory(base, DOC.read_text(encoding="utf-8"))
    if root:
        sha = (root / "main").read_text(encoding="ascii").strip()
    else:
        ref = subprocess.run(
            ["git", "ls-remote", "--exit-code", "--refs",
             f"https://github.com/{REPO}.git", "refs/heads/main"],
            check=True, capture_output=True, text=True, timeout=45,
        ).stdout
        sha, _, branch = ref.rstrip("\n").partition("\t")
        if branch != "refs/heads/main":
            raise ValueError("expected one upstream main ref")
    if not re.fullmatch("[0-9a-f]{40}", sha):
        raise ValueError("expected upstream commit SHA")
    current = definitions(read(sha, DEFS))
    version = read(sha, VERSION).decode()
    parts = dict(re.findall(r"set\(LLVM_VERSION_(MAJOR|MINOR|PATCH|SUFFIX) *([\w.-]*)\)", version))
    release = ".".join(parts[key] for key in ("MAJOR", "MINOR", "PATCH")) + parts.get("SUFFIX", "")
    print(f"LLVM main {release}, commit {sha}, {len(current)} definitions")
    before = {name for name, _ in base.values()}
    after = {name for name, _ in current.values()}
    for label, names in [("Added", after - before), ("Removed", before - after)]:
        print(f"{label} definition names: {', '.join(sorted(names)) or 'none'}")
    if before != after:
        print("::warning::Review upstream LLVM changes. Definition names can differ from assembly spellings.")


if __name__ == "__main__":
    main()
