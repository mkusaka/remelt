"""Validate the proof inventory and fail when the reviewed implementation drifts."""
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

root = Path(__file__).resolve().parents[1]
inventory = json.loads((root / "docs/proofs.json").read_text())
sources = {p.relative_to(root).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
           for folder,pattern in (("src","*.rs"), ("src","*.ll"), ("src","*.py"), ("proofs","*.rs"), ("proofs","*.py"),
                                  ("scripts","prove-*.sh"))
           for p in (root/folder).rglob(pattern)}
changes = sorted(set(sources.items()) ^ set(inventory["reviewed_sources"].items()))
if changes:
    raise SystemExit("Review correspondence and update docs/proofs.json for " +
                     ", ".join(sorted({name for name,_ in changes})))

kani = {}
for name in sources:
    text = (root/name).read_text()
    if name.startswith("proofs/") and name.endswith(".rs"):
        if re.search(r"\b(?:admit|assume|axiom|external_body|assume_specification)\b",text):
            raise SystemExit(f"check trusted assumptions in {name}")
    if name == "src/proofs.rs" or name.startswith("scripts/prove-"):
        items = re.findall(r"#\[kani::proof\]\s*(?:#\[kani::unwind\((\d+)\)\]\s*)?fn (\w+)\(",text)
        if len(items) != text.count("#[kani::proof]"):
            raise SystemExit(f"unexpected harness syntax in {name}")
        if items:
            kani[name] = {n: int(u) if u else None for u,n in items}
            if len(kani[name]) != len(items):
                raise SystemExit(f"duplicate harness in {name}")
expected = {}
for suite in inventory["suites"]:
    if suite["tool"].startswith("Kani"):
        for prop in suite["properties"]:
            dest = expected.setdefault(suite["source"],{})
            if prop["name"] in dest:
                raise SystemExit("duplicate manifest property")
            dest[prop["name"]] = prop["unwind"]
if expected != kani:
    raise SystemExit("Kani harness names or unwind bounds differ from the proof inventory")
models = {name for name in sources if name.startswith("proofs/") and name.endswith(".rs")}
models.remove("proofs/atomic.rs")
models.remove("proofs/intrinsics.rs")
tracked = {s["source"] for s in inventory["suites"] if s["tool"].startswith("Verus")}
if tracked != models | {"proofs/pack.py", "proofs/runtime.py", "proofs/limits.py", "proofs/dispatch.py", "proofs/address.py", "proofs/locate.py", "proofs/global.py", "proofs/parser.py", "proofs/decimal.py", "proofs/fpclass.py", "proofs/optimize.py", "proofs/recursive.py", "proofs/labels.py", "proofs/variadic.py", "proofs/position.py", "proofs/leaf.py"}:
    raise SystemExit("missing or extraneous Verus proof source")
entries = {s["source"]: s for s in inventory["suites"]}
if len(entries) != len(inventory["suites"]):
    raise SystemExit("duplicate proof suite")
artifacts = {n for n in sources if n.startswith("proofs/")} - {"proofs/controls.py"}
if set(entries) != artifacts | set(kani):
    raise SystemExit("untracked proof suite or stale inventory entry")
for name in sorted(tracked):
    unit = (root/name).read_text()
    if name.endswith(".py"):
        unit = subprocess.check_output([sys.executable, "-B", name], cwd=root, text=True)
    if re.search(r"\b(?:admit|assume|axiom|external_body|assume_specification|external|assume_specification_for)\b", unit):
        raise SystemExit(f"check trusted assumptions in {name}")
    functions = re.findall(r"^ *(?:pub\(crate\) )?(?:proof )?fn (?!main\()(\w+)(?:<[^>]+>)?\(", unit, re.M)
    if not functions or functions != entries[name]["functions"]:
        raise SystemExit(f"review Verus functions in {name}: {functions}")
obligations = sum(entries[name]["verified_obligations"] for name in tracked)
runs = sum(prop.get("runs", 1) for suite in inventory["suites"]
           if suite["tool"].startswith("Kani") for prop in suite["properties"])
print(f"Reviewed {len(sources)} sources. Expected {sum(map(len, kani.values()))} Kani harnesses "
      f"in {runs} executions and {obligations} Verus obligations in {len(tracked)} units.")
