"""One-step invariant for a closed scalar local static in a single guest."""
from pathlib import Path
import re
import subprocess
import sys


def query(source):
    def fields(pattern):
        matches = list(re.finditer(pattern, source))
        if len(matches) != 1:
            raise SystemExit(f"review local static lowering: {pattern}")
        return matches[0].groups()

    empty, = fields(r"icmp (eq|ne) i8 {byte}, 0")
    skip, = fields(r"icmp (eq|ne) i32 {acquired}, 0")
    slow = fields(r"br i1 {empty}, label %{(\w+)}, label %{(\w+)}")
    init = fields(r"br i1 {skip}, label %{(\w+)}, label %{(\w+)}")
    acquired, = fields(r"{acquired} = add i32 0, (\d+)")
    published, = fields(r"store atomic i8 (\d+), ptr {guard} release, align 8")
    if set(slow) != {"slow", "done"} or set(init) != {"init", "done"}:
        raise SystemExit("review local static branches")
    tests = {"eq": "=", "ne": "distinct"}
    want_slow = str(slow[0] == "slow").lower()
    want_init = str(init[0] == "init").lower()
    # A fresh image has guard = 0. A published one contains the literal.
    # The first call initializes and returns it. All later calls bypass
    # the store and preserve the published state.
    return f"""(reset)
(set-logic QF_BV)
(declare-const guard (_ BitVec 8))
(declare-const old (_ BitVec 32))
(declare-const literal (_ BitVec 32))
(assert (or (= guard #x00) (and (= guard #x01) (= old literal))))
(define-fun slow () Bool (= {want_slow} ({tests[empty]} guard #x00)))
(define-fun init () Bool
  (and slow (= {want_init} ({tests[skip]} (_ bv{acquired} 32) (_ bv0 32)))))
(define-fun next () (_ BitVec 8) (ite init (_ bv{published} 8) guard))
(define-fun result () (_ BitVec 32) (ite init literal old))
(assert (not (and (= slow (= guard #x00))
                  (= init (= guard #x00))
                  (= next #x01)
                  (= result literal))))
(check-sat)
"""


source = Path("src/local_static.rs").read_text()
queries = {"original": query(source)}
for before, after in [
    ("icmp eq i8", "icmp ne i8"),
    ("icmp eq i32", "icmp ne i32"),
    ("label %{slow}, label %{done}", "label %{done}, label %{slow}"),
    ("label %{done}, label %{init}", "label %{init}, label %{done}"),
    ("add i32 0, 1", "add i32 0, 0"),
    ("store atomic i8 1", "store atomic i8 0"),
]:
    if source.count(before) != 1:
        raise SystemExit(f"review local static mutation: {before}")
    queries[before] = query(source.replace(before, after))
run = subprocess.run([sys.argv[1], "-in"], input="".join(queries.values()),
                     text=True, capture_output=True, check=True)
for name, result in zip(queries, run.stdout.splitlines(), strict=True):
    expected = "unsat" if name == "original" else "sat"
    if expected != result:
        raise SystemExit(f"{name}: expected {expected}, got {result}")
print("local static: publication and six negative controls verified")
