"""Induction over one validated, public, zero-offset C++ inheritance chain."""
from pathlib import Path
import re
import subprocess
import sys


# Fix the control flow, SSA operands and metadata loads. Extract the two
# displacements, branch predicates and returned pointer values independently.
pattern = r"""define ptr @__dynamic_cast\(ptr %object, ptr %source, ptr %target, i64 %offset\) \{
entry:
  %missing = icmp (eq|ne) ptr %object, null
  br i1 %missing, label %fail, label %lookup
lookup:
  %vptr = load ptr, ptr %object
  %cell = getelementptr inbounds i8, ptr %vptr, i64 (-?\d+)
  %info = load ptr, ptr %cell
  br label %walk
walk:
  %current = phi ptr \[ %info, %lookup \], \[ %parent, %next \]
  %hit = icmp (eq|ne) ptr %current, %target
  br i1 %hit, label %success, label %step
step:
  %kind = load ptr, ptr %current
  %derived = icmp (eq|ne) ptr %kind, @_ZTVN10__cxxabiv120__si_class_type_infoE
  %more = icmp (eq|ne) ptr %current, %source
  %again = (and|or) i1 %derived, %more
  br i1 %again, label %next, label %fail
next:
  %base = getelementptr inbounds i8, ptr %current, i64 (-?\d+)
  %parent = load ptr, ptr %base
  br label %walk
success:
  ret ptr (%object|null)
fail:
  ret ptr (%object|null)
\}"""


def query(body):
    match = re.fullmatch(pattern, body.strip())
    if not match:
        raise SystemExit("review class cast control flow")
    missing, cell, hit, derived, more, again, base, success, failure = match.groups()
    pred = {"eq": "=", "ne": "distinct"}
    value = {"%object": "obj", "null": "0"}
    # Number the unique descriptors by distance from the dynamic class.
    # Source is on this path. Its strict descendant target is either
    # below it on the path or absent, represented by -1. A successful
    # step has a valid parent and cannot skip the target.
    return f"""(reset)
(set-logic QF_LIA)
(declare-const obj Int)
(declare-const root Int)
(declare-const src Int)
(declare-const dst Int)
(declare-const i Int)
(assert (<= 0 obj))
(assert (<= 0 src root))
(assert (or (= dst (- 1)) (and (<= 0 dst) (< dst src))))
(define-fun valid ((pos Int)) Bool
  (and (<= 0 pos src) (or (= dst (- 1)) (<= pos dst))))
(define-fun missing () Bool ({pred[missing]} obj 0))
(define-fun hit () Bool ({pred[hit]} i dst))
(define-fun derived () Bool ({pred[derived]} (< i root) true))
(define-fun more () Bool ({pred[more]} i src))
(define-fun advance () Bool ({again} derived more))
(define-fun expected () Int (ite (= dst (- 1)) 0 obj))
(assert (not (and
  (= missing (= obj 0))
  (=> missing (= {value[failure]} 0))
  (=> (not missing) (and (= {16 + int(cell)} 8) (valid 0)))
  (=> (and (not missing) (valid i))
    (ite hit (= {value[success]} expected)
      (ite advance
        (and (= {int(base)} 16) (< i root) (valid (+ i 1))
             (< (- src (+ i 1)) (- src i)))
        (= {value[failure]} expected)))))))
(check-sat)
"""


body = Path("src/class-cast.ll").read_text()
queries = {"original": query(body)}
for old, new in [
    ("missing = icmp eq", "missing = icmp ne"),
    ("i64 -8", "i64 -16"),
    ("hit = icmp eq", "hit = icmp ne"),
    ("derived = icmp eq", "derived = icmp ne"),
    ("more = icmp ne", "more = icmp eq"),
    ("again = and", "again = or"),
    ("i64 16", "i64 8"),
    ("ret ptr %object", "ret ptr null"),
    ("ret ptr null", "ret ptr %object"),
]:
    if body.count(old) != 1:
        raise SystemExit(f"review class cast mutation: {old}")
    queries[old] = query(body.replace(old, new))
run = subprocess.run([sys.argv[1], "-in"], input="".join(queries.values()),
                     text=True, capture_output=True, check=True)
for name, result in zip(queries, run.stdout.splitlines(), strict=True):
    expected = "unsat" if name == "original" else "sat"
    if result != expected:
        raise SystemExit(f"{name}: expected {expected}, got {result}")
print("class cast: verified induction and 9 negative controls")
